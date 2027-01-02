//! Bind and release over a fixture host tree and a fake PCI core: every
//! step forced to fail, refused postures and groups, unreadable host state,
//! the owner lock, and release restoring exactly the recorded state.

use std::fs;
use std::io;
use std::net::Ipv4Addr;
use std::os::unix::fs::symlink;
use std::path::Path;

use super::binder::{
    BindError, BindRequest, Binder, DeviceState, EarlierBoot, EniRequest, OtherRecord, Released,
    VfioPosture, mappings_path, prepare_state_dir, private_state_dir, sole_member,
};
use super::eni::EniError;
use super::fake_links::{self, Address, Link};
use super::fake_routes::READ6;
use super::fixture::{
    BDF, BOOT, CONFIG, ENI, ENI_BDF, ENI_MAC, FakeKernel, FakeMetadata, Fixture, INSTANCE,
    LOOPBACK_LOCAL, RELEASE, ROUTE_READ, SRCVERSION, StandInOverflow, VOLUME,
    assert_exited_children_wait, group_of, make_fifo, neighbor_entry, owner_dir, record_at,
    release,
};
use super::group::{CONTAINER_SET, VIABLE};
use super::host::{Host, Kernel};
use super::identity::{ControllerIdentity, IdentityError};
use super::kind::{DeviceKind, DeviceRequest};
use super::listing;
use super::lock::{DeviceLock, OwnerLock};
use super::mappings::{MAPPINGS_BYTES, Mappings, MappingsError};
use super::mappings_tests::replaced_once;
use super::record_step::{RecordStep, SCRIPT, Script};
use super::unused_again_tests::{Step, under};
use super::wc::{KernelFault, ManifestStep, ModuleLine, WcError};

pub(super) const ALLOWLISTED: VfioPosture = VfioPosture {
    allow_no_iommu: true,
};

pub(super) fn new_binder(fixture: &Fixture) -> Binder<FakeKernel> {
    Binder {
        host: fixture.host.clone(),
        kernel: FakeKernel::new(&fixture.host),
        state_dir: fixture.state_dir(),
    }
}

/// Binds `volume` alone under the fixture's approved write-combining module.
pub(super) fn bind_volume(
    binder: &Binder<FakeKernel>,
    volume: &str,
    posture: VfioPosture,
) -> Result<Mappings, BindError> {
    let manifest = Fixture::manifest_of(&binder.host);
    let request = BindRequest {
        device: Some(DeviceRequest::ebs(volume)),
        eni: None,
        posture,
        wc: &manifest,
        others: &[],
    };
    binder.bind(&request)
}

/// A bind takes the device's driver, IDs and IOMMU group, the host's IOMMU
/// class and the instance and boot it stamps its record with from sysfs and
/// procfs. Each is the kernel's own only where no mount covers it: under a
/// mount the driver link can name a driver the device is not bound to, and
/// a write to the driver's files reaches the mount. A bind under a mount
/// over one of them refuses before any driver write. The same bind under
/// the mounts a stock distribution lists goes through.
#[test]
fn a_bind_reads_no_device_or_host_entry_under_a_mount() {
    const STOCK: &str = "/dev/nvme0n1p1 / xfs rw 0 0\n\
        proc /proc proc rw 0 0\n\
        sysfs /sys sysfs rw 0 0\n\
        cgroup2 /sys/fs/cgroup cgroup2 rw 0 0\n\
        binfmt_misc /proc/sys/fs/binfmt_misc binfmt_misc rw 0 0\n\
        debugfs /sys/kernel/debug debugfs rw 0 0\n\
        configfs /sys/kernel/config configfs rw 0 0\n";
    let bound = |cover: Option<&str>| {
        let fixture = Fixture::new(4096);
        let tail = cover.map_or(String::new(), |at| format!("tmpfs {at} tmpfs rw 0 0\n"));
        fixture.mounts(&format!("{STOCK}{tail}"));
        let binder = new_binder(&fixture);
        let bound = bind_volume(&binder, VOLUME, ALLOWLISTED).map(drop);
        (bound.is_ok(), untouched(&binder))
    };
    assert_eq!(bound(None), (true, false), "premise: a stock table");
    // A link is read in its directory, so the mount that covers the
    // function's driver or IOMMU group link is one over the function.
    let function = format!("/sys/bus/pci/devices/{BDF}");
    let entries = ["driver_override", "vendor"];
    let covers = entries
        .iter()
        .map(|entry| format!("{function}/{entry}"))
        .chain(
            [
                function.as_str(),
                "/sys/class/nvme",
                "/sys/class/nvme/nvme1/serial",
                "/sys/class/iommu",
                "/sys/bus/pci/drivers/vfio-pci",
                "/sys/devices/virtual/dmi/id/board_asset_tag",
                "/proc/sys/kernel/random/boot_id",
            ]
            .map(str::to_owned),
        );
    let mut read = Vec::new();
    for cover in covers {
        if bound(Some(&cover)) != (false, true) {
            read.push(cover);
        }
    }
    assert_eq!(read, [] as [String; 0], "entries a bind read under a mount");
}

pub(super) fn observed(fixture: &Fixture, bdf: &str) -> (Option<String>, Option<String>) {
    (
        fixture.host.driver(bdf),
        fixture.host.driver_override(bdf).flatten(),
    )
}

pub(super) fn untouched(binder: &Binder<FakeKernel>) -> bool {
    binder.kernel.writes.borrow().is_empty()
}

#[test]
fn bind_moves_only_the_volume_s_controller_and_records_it() {
    let fixture = Fixture::new(4096);
    // An unrelated, unbound device with the full EBS PCI identity is never touched.
    fixture.file("sys/bus/pci/devices/0000:00:1d.0/vendor", "0x1d0f\n");
    fixture.file("sys/bus/pci/devices/0000:00:1d.0/device", "0x8061\n");
    fixture.file(
        "sys/bus/pci/devices/0000:00:1d.0/driver_override",
        "(null)\n",
    );
    let binder = new_binder(&fixture);
    let mappings = bind_volume(&binder, "vol0123456789abcdef0", ALLOWLISTED).unwrap();
    assert_eq!(
        observed(&fixture, BDF),
        (Some("vfio-pci".into()), Some("vfio-pci".into()))
    );
    assert_eq!(
        observed(&fixture, "0000:00:04.0"),
        (Some("nvme".into()), None),
        "the boot volume stays on nvme"
    );
    assert_eq!(observed(&fixture, "0000:00:1d.0"), (None, None));
    assert!(
        binder
            .kernel
            .writes
            .borrow()
            .iter()
            .all(|(path, value)| path.contains(BDF) || value == BDF)
    );
    assert!(
        !binder
            .kernel
            .writes
            .borrow()
            .iter()
            .any(|(path, _)| path.ends_with("new_id"))
    );
    assert_eq!(
        (mappings.instance.as_str(), mappings.boot.as_str()),
        (INSTANCE, BOOT)
    );
    assert_eq!(
        (
            mappings.nvme.as_ref().unwrap().volume.as_str(),
            mappings.nvme.as_ref().unwrap().bdf.as_str(),
            mappings.nvme.as_ref().unwrap().nsid
        ),
        (VOLUME, BDF, 1)
    );
    assert_eq!(
        (
            mappings.nvme.as_ref().unwrap().sector_size,
            mappings.nvme.as_ref().unwrap().capacity
        ),
        (4096, 64 << 30)
    );
    assert_eq!(
        (
            mappings.nvme.as_ref().unwrap().original_driver.as_str(),
            mappings.nvme.as_ref().unwrap().original_override.as_deref()
        ),
        ("nvme", None)
    );
    assert_eq!(
        Mappings::read(&mappings_path(&fixture.state_dir())).unwrap(),
        mappings
    );
    // A second bind refuses while the first is recorded.
    assert!(matches!(
        bind_volume(&binder, VOLUME, ALLOWLISTED),
        Err(BindError::AlreadyBound { .. })
    ));
}

/// A volume ID that the fixture's host lists no controller for.
const UNLISTED: &str = "vol-0fedcba9876543210";

/// Sets the modification time of the entry at `path`, a file, a directory or
/// a FIFO, to a fixed past instant: a write of the entry in place would move
/// its modification time off that instant.
pub(super) fn aged(path: &Path) {
    use std::os::unix::fs::OpenOptionsExt;
    use std::time::{Duration, SystemTime};
    let past = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    // An open for reading that does not wait returns at once for a FIFO with no writer.
    let opened = fs::File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
        .unwrap();
    opened.set_modified(past).unwrap();
}

/// What stands at `path`, following no link there: the entry's inode, its
/// type and mode, its modification time and, for a regular file, its bytes.
pub(super) fn standing(path: &Path) -> (u64, u32, std::time::SystemTime, Option<Vec<u8>>) {
    use std::os::unix::fs::MetadataExt;
    let entry = fs::symlink_metadata(path).unwrap();
    let bytes = entry.is_file().then(|| fs::read(path).unwrap());
    (entry.ino(), entry.mode(), entry.modified().unwrap(), bytes)
}

/// A bind of a state directory that holds a mappings record refuses with
/// `AlreadyBound`, and the refusal says what it shows: the state directory
/// as the binder was given it, the volume the refused request named, and
/// that the bind was not performed. The second binder names the state
/// directory through a link, and its requests name the recorded volume,
/// then a volume the host does not list, then the ENI alone: the text holds
/// the link's path and what each request named, and nothing of the record.
/// Each refusal leaves the record's file, its modification time and its
/// bytes as they stood, and writes no driver file.
#[test]
fn a_bind_over_a_record_names_the_directory_and_the_requested_volume_and_leaves_the_record() {
    let fixture = Fixture::new(4096);
    bind_volume(&new_binder(&fixture), VOLUME, ALLOWLISTED).unwrap();
    let record = mappings_path(&fixture.state_dir());
    aged(&record);
    let written = standing(&record);
    assert!(
        written.3.is_some(),
        "premise: the bind wrote a regular file"
    );
    let alias = fixture.root.join("run-alias");
    symlink(fixture.state_dir(), &alias).unwrap();
    let second = Binder {
        state_dir: alias.clone(),
        ..new_binder(&fixture)
    };
    for requested in [Some(VOLUME), Some(UNLISTED), None] {
        let refusal = match requested {
            Some(volume) => bind_volume(&second, volume, ALLOWLISTED),
            None => bind_eni(&second, None, &FakeMetadata::new()),
        }
        .unwrap_err();
        let of_volume = requested.map_or(String::new(), |volume| format!(" of volume {volume:?}"));
        assert_eq!(
            refusal.to_string(),
            format!(
                "AlreadyBound: a mappings record exists in {alias:?}; the requested bind{of_volume} \
                 was not performed"
            )
        );
        assert!(
            matches!(
                &refusal,
                BindError::AlreadyBound { state_dir, requested_volume }
                    if *state_dir == alias && requested_volume.as_deref() == requested
            ),
            "{refusal:?}"
        );
        assert_eq!(
            standing(&record),
            written,
            "{requested:?}: the record's file, its modification time and its bytes"
        );
        assert!(
            untouched(&second),
            "{requested:?}: the refusal writes no driver file"
        );
    }
}

/// The refusal looks the record's name up and makes no check of the
/// request, and the entry's content does not decide it: over an entry at
/// that name that no reader takes as a record, it refuses a request of a
/// volume the host does not list, ahead of that volume's resolution, and a
/// request that names no device, ahead of the request's own check, as it
/// refuses a request of an ENI alone whose peer list that check refuses.
/// The entry stands as it stood: its inode, its mode, its modification
/// time, set to a past instant ahead of the binds, and its bytes. The case
/// does not watch the entry for a read.
#[test]
fn a_bind_over_an_entry_that_no_reader_takes_as_a_record_refuses_as_already_bound() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let record = mappings_path(&fixture.state_dir());
    fs::write(&record, "no record\n").unwrap();
    aged(&record);
    let planted = standing(&record);
    let manifest = Fixture::manifest_of(&binder.host);
    for (device, requested, of_volume) in [
        (
            Some(DeviceRequest::ebs(UNLISTED)),
            Some(UNLISTED),
            format!(" of volume {UNLISTED:?}"),
        ),
        (None, None, String::new()),
    ] {
        let request = BindRequest {
            device,
            eni: None,
            posture: ALLOWLISTED,
            wc: &manifest,
            others: &[],
        };
        let refusal = binder.bind(&request).unwrap_err();
        // The variant and its two fields, ahead of the text: another refusal that printed the same
        // words would not pass.
        assert!(
            matches!(
                &refusal,
                BindError::AlreadyBound { state_dir, requested_volume }
                    if *state_dir == fixture.state_dir()
                        && requested_volume.as_deref() == requested
            ),
            "{refusal:?}"
        );
        assert_eq!(
            refusal.to_string(),
            format!(
                "AlreadyBound: a mappings record exists in {:?}; the requested bind{of_volume} \
                 was not performed",
                fixture.state_dir()
            )
        );
    }
    // A request of an ENI alone whose peer list the request's own check refuses, empty or one longer
    // than the key ring counts: the refusal by the entry comes first for it as well, and names no
    // volume.
    let metadata = FakeMetadata::new();
    let crowded: Vec<Ipv4Addr> = (0..=u16::MAX as u32)
        .map(|at| Ipv4Addr::from(0x0a00_0000 + at))
        .collect();
    for peers in [&[][..], &crowded[..]] {
        let request = BindRequest {
            device: None,
            eni: Some(EniRequest {
                id: ENI,
                peers,
                metadata: &metadata,
            }),
            posture: ALLOWLISTED,
            wc: &manifest,
            others: &[],
        };
        let refusal = binder.bind(&request).unwrap_err();
        assert!(
            matches!(
                &refusal,
                BindError::AlreadyBound { state_dir, requested_volume: None }
                    if *state_dir == fixture.state_dir()
            ),
            "a peer list of {}: {refusal:?}",
            peers.len()
        );
    }
    assert_eq!(
        standing(&record),
        planted,
        "the entry's file, its modification time and its bytes"
    );
    assert_eq!(fs::read(&record).unwrap(), b"no record\n");
    assert!(untouched(&binder));
}

/// The entry's type does not decide the refusal either, where it is no
/// symbolic link: over a directory and over a FIFO at the record's name, a
/// bind of a volume the host does not list refuses as `AlreadyBound`,
/// ahead of that volume's resolution, with the state directory and that
/// volume. Each entry stands as it stood, by its inode, its type and mode
/// and its modification time, and no driver file is written. No writer
/// holds the FIFO, so a bind that opened the entry to read it would wait at
/// that open: each bind runs on a thread of its own, and the case fails
/// where the refusal has not come within a minute. Ahead of that failure
/// the case opens both ends of the FIFO, so that a bind which waits there
/// returns and ends its fixture, which the cases beside this one wait for.
/// A fixture's end removes its scratch tree, so the bind's thread sends its
/// fixture back with its answer, and the tree stands until the entry has
/// been read again.
#[test]
fn a_bind_over_a_directory_or_a_fifo_at_the_record_s_name_refuses_as_already_bound() {
    use std::os::unix::fs::OpenOptionsExt;
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::time::Duration;
    let limit = Duration::from_secs(60);
    for fifo in [false, true] {
        let fixture = Fixture::new(4096);
        let state_dir = fixture.state_dir();
        let record = mappings_path(&state_dir);
        if fifo {
            make_fifo(&record);
        } else {
            fs::create_dir(&record).unwrap();
        }
        aged(&record);
        let planted = standing(&record);
        let (sent, received) = mpsc::channel();
        std::thread::spawn(move || {
            let binder = new_binder(&fixture);
            let refusal = bind_volume(&binder, UNLISTED, ALLOWLISTED);
            let _ = sent.send((refusal, untouched(&binder), fixture));
        });
        let (refusal, unwritten, _fixture) = match received.recv_timeout(limit) {
            Ok(answered) => answered,
            Err(RecvTimeoutError::Timeout) => {
                let _reader = release(&record);
                let writer = fs::File::options()
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(&record);
                drop(writer);
                let _ = received.recv_timeout(Duration::from_secs(10));
                panic!("a FIFO: {fifo}: the bind did not return within {limit:?}")
            }
            Err(RecvTimeoutError::Disconnected) => {
                panic!("a FIFO: {fifo}: the bind's thread ended with no answer")
            }
        };
        assert!(
            matches!(
                &refusal,
                Err(BindError::AlreadyBound { state_dir: named, requested_volume })
                    if *named == state_dir && requested_volume.as_deref() == Some(UNLISTED)
            ),
            "a FIFO: {fifo}: {refusal:?}"
        );
        assert_eq!(standing(&record), planted, "a FIFO: {fifo}");
        assert!(
            unwritten,
            "a FIFO: {fifo}: the refusal writes no driver file"
        );
    }
}

/// The lock's refusal comes ahead of the refusal by a standing entry: while
/// another holder has the state directory's lock, a bind over an entry at
/// the record's name refuses with the lock's `WouldBlock`, and not with
/// `AlreadyBound`. Once the holder lets go, the same bind refuses by the
/// entry, which stands as it stood. The case holds which refusal a caller
/// gets; it does not show when the lookup of the name ran.
#[test]
fn a_bind_beside_a_held_owner_lock_refuses_by_the_lock_ahead_of_a_standing_record() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let record = mappings_path(&fixture.state_dir());
    fs::write(&record, "no record\n").unwrap();
    let held = OwnerLock::acquire(&fixture.state_dir()).unwrap();
    let refusal = bind_volume(&binder, UNLISTED, ALLOWLISTED).unwrap_err();
    let bare = |error: &io::Error| {
        error.kind() == io::ErrorKind::WouldBlock
            && error.raw_os_error().is_none()
            && error.get_ref().is_none()
    };
    assert!(
        matches!(&refusal, BindError::Lock(error) if bare(error)),
        "a held lock refuses with the kind `WouldBlock` alone, with no error number and no \
         inner error: {refusal:?}"
    );
    drop(held);
    let refusal = bind_volume(&binder, UNLISTED, ALLOWLISTED).unwrap_err();
    assert!(
        matches!(&refusal, BindError::AlreadyBound { .. }),
        "{refusal:?}"
    );
    assert_eq!(fs::read(&record).unwrap(), b"no record\n");
    assert!(untouched(&binder));
}

#[test]
fn an_iommu_host_binds_without_the_allowlist() {
    let fixture = Fixture::new(4096);
    fs::create_dir(fixture.host.sys.join("class/iommu/dmar0")).unwrap();
    fixture.file(
        "sys/module/vfio/parameters/enable_unsafe_noiommu_mode",
        "N\n",
    );
    bind_volume(
        &new_binder(&fixture),
        VOLUME,
        VfioPosture {
            allow_no_iommu: false,
        },
    )
    .unwrap();
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("vfio-pci"));
}

#[test]
fn every_failed_bind_step_restores_the_kernel_driver_and_reports_the_state() {
    for step in ["driver_override", "nvme/unbind", "vfio-pci/bind"] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        binder.kernel.fail.replace(Some(step));
        let Err(BindError::Step {
            state:
                DeviceState {
                    driver,
                    driver_override,
                    ..
                },
            ..
        }) = bind_volume(&binder, VOLUME, ALLOWLISTED)
        else {
            panic!("{step} must fail the bind");
        };
        assert_eq!(
            (driver.as_deref(), driver_override),
            (Some("nvme"), None),
            "{step}"
        );
        assert!(
            !mappings_path(&fixture.state_dir()).exists(),
            "{step} leaves no record once restored"
        );
    }
    // A bind the kernel accepted without acting on fails verification and restores.
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    binder.kernel.ignore.replace(Some("vfio-pci/bind"));
    assert!(matches!(
        bind_volume(&binder, VOLUME, ALLOWLISTED),
        Err(BindError::Step { step: "bind", .. })
    ));
    assert_eq!(observed(&fixture, BDF), (Some("nvme".into()), None));
    // A record that cannot be written stops the bind before any driver write.
    let fixture = Fixture::new(4096);
    fs::create_dir_all(fixture.state_dir().join("mappings.tmp/blocker")).unwrap();
    let binder = new_binder(&fixture);
    assert!(matches!(
        bind_volume(&binder, VOLUME, ALLOWLISTED),
        Err(BindError::Step {
            step: "mappings",
            ..
        })
    ));
    assert!(untouched(&binder));
}

#[test]
fn a_refusal_by_the_second_check_makes_no_driver_write() {
    use super::record_step::{RecordStep, SCRIPT, Script};
    let fixture = Fixture::new(4096);
    // `RecordStep::Link` falls between the first and second swap-table checks.
    let swaps = fixture.host.proc.join("swaps");
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(move |step| {
            if step == RecordStep::Link {
                fs::remove_file(&swaps).unwrap();
            }
        }),
    }));
    let binder = new_binder(&fixture);
    let refused = bind_volume(&binder, VOLUME, ALLOWLISTED);
    let reached = SCRIPT.take().unwrap().reached;
    let links = reached.iter().filter(|(step, _)| *step == RecordStep::Link);
    assert_eq!(links.count(), 1, "{reached:?}");
    assert!(
        matches!(
            refused,
            Err(BindError::Identity(IdentityError::Unverifiable("swaps")))
        ),
        "{refused:?}"
    );
    assert!(untouched(&binder), "{:?}", binder.kernel.writes.borrow());
    assert_eq!(observed(&fixture, BDF), (Some("nvme".into()), None));
    assert!(!mappings_path(&fixture.state_dir()).exists());
}

#[test]
fn an_original_override_naming_another_driver_is_restored_with_the_kernel_driver() {
    // The kernel leaves a device on its driver when its override later names another.
    let original = || {
        let fixture = Fixture::new(4096);
        fixture.file(
            &format!("sys/bus/pci/devices/{BDF}/driver_override"),
            "vfio-pci\n",
        );
        fixture
    };
    let fixture = original();
    let binder = new_binder(&fixture);
    let mappings = bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    assert_eq!(
        mappings.nvme.as_ref().unwrap().original_override.as_deref(),
        Some("vfio-pci")
    );
    binder.release(&[]).unwrap();
    assert_eq!(
        observed(&fixture, BDF),
        (Some("nvme".into()), Some("vfio-pci".into()))
    );
    let fixture = original();
    let binder = new_binder(&fixture);
    binder.kernel.fail.replace(Some("vfio-pci/bind"));
    let failed = bind_volume(&binder, VOLUME, ALLOWLISTED);
    assert!(
        matches!(failed, Err(BindError::Step { step: "bind", .. })),
        "{failed:?}"
    );
    assert_eq!(
        observed(&fixture, BDF),
        (Some("nvme".into()), Some("vfio-pci".into()))
    );
    assert!(!mappings_path(&fixture.state_dir()).exists());
}

#[test]
fn a_bind_that_dies_midway_leaves_a_record_release_restores() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    // A restore the kernel ignores keeps the record, as a bind killed after its unbind would.
    binder.kernel.fail.replace(Some("vfio-pci/bind"));
    binder.kernel.ignore.replace(Some("nvme/bind"));
    let Err(BindError::Unrestored(both)) = bind_volume(&binder, VOLUME, ALLOWLISTED) else {
        panic!("a bind whose restore fails reports both errors");
    };
    assert!(matches!(both.0, BindError::Step { step: "bind", .. }));
    assert!(matches!(
        both.1,
        BindError::Step {
            step: "restore",
            ..
        }
    ));
    assert_eq!(observed(&fixture, BDF), (None, None));
    assert!(mappings_path(&fixture.state_dir()).exists());
    binder.kernel.ignore.replace(None);
    binder.release(&[]).unwrap();
    assert_eq!(observed(&fixture, BDF), (Some("nvme".into()), None));
}

#[test]
fn contradictory_postures_groups_used_devices_and_unreadable_state_refuse_before_any_write() {
    type Case = (fn(&Fixture), VfioPosture);
    let postures: [Case; 5] = [
        (
            |_| {},
            VfioPosture {
                allow_no_iommu: false,
            },
        ),
        (
            // An unreadable no-IOMMU parameter establishes neither posture:
            // a guest IOMMU is visible, and the parameter's value is unknown.
            |f| {
                fs::create_dir(f.host.sys.join("class/iommu/dmar0")).unwrap();
                let parameter = f
                    .host
                    .sys
                    .join("module/vfio/parameters/enable_unsafe_noiommu_mode");
                fs::remove_file(&parameter).unwrap();
                fs::create_dir(&parameter).unwrap();
            },
            VfioPosture {
                allow_no_iommu: false,
            },
        ),
        (
            |f| fs::remove_dir(f.host.sys.join("bus/pci/drivers/vfio-pci")).unwrap(),
            ALLOWLISTED,
        ),
        (
            |f| fs::create_dir(f.host.sys.join("class/iommu/dmar0")).unwrap(),
            ALLOWLISTED,
        ),
        (
            |f| {
                f.file(
                    "sys/module/vfio/parameters/enable_unsafe_noiommu_mode",
                    "N\n",
                )
            },
            ALLOWLISTED,
        ),
    ];
    for (edit, posture) in postures {
        let fixture = Fixture::new(4096);
        edit(&fixture);
        let binder = new_binder(&fixture);
        assert!(matches!(
            bind_volume(&binder, VOLUME, posture),
            Err(BindError::Posture)
        ));
        assert!(untouched(&binder));
    }
    // An unreadable IOMMU class establishes neither posture nor the VFIO
    // backend the kernel configuration must build, and the kernel check
    // refuses first.
    let fixture = Fixture::new(4096);
    let class = fixture.host.sys.join("class/iommu");
    fs::remove_dir(&class).unwrap();
    fs::write(&class, "").unwrap();
    let binder = new_binder(&fixture);
    assert!(matches!(
        bind_volume(&binder, VOLUME, ALLOWLISTED),
        Err(BindError::Wc(WcError::Interface("iommu")))
    ));
    assert!(untouched(&binder));
    let groups: [fn(&Fixture); 2] = [
        |f| fs::write(f.host.pci(BDF).join("iommu_group/devices/0000:00:1e.0"), "").unwrap(),
        |f| {
            fs::remove_dir_all(f.host.pci(BDF).join("iommu_group")).unwrap();
            fs::create_dir(f.host.sys.join("class/iommu/dmar0")).unwrap();
            f.file(
                "sys/module/vfio/parameters/enable_unsafe_noiommu_mode",
                "N\n",
            );
        },
    ];
    for edit in groups {
        let fixture = Fixture::new(4096);
        edit(&fixture);
        let binder = new_binder(&fixture);
        assert!(matches!(
            bind_volume(&binder, VOLUME, ALLOWLISTED),
            Err(BindError::Group)
        ));
        assert!(untouched(&binder));
    }
    type Refusal = (fn(&Fixture), fn(&BindError) -> bool);
    let refusals: [Refusal; 7] = [
        (
            |f| f.file("sys/class/block/nvme1n1/dev", "259:99\n"),
            |e| matches!(e, BindError::Identity(IdentityError::Substituted(n)) if n == "nvme1n1"),
        ),
        (
            |f| f.mounts("/dev/nvme1n1 /data xfs rw 0 0\n"),
            |e| matches!(e, BindError::Identity(IdentityError::InUse(_))),
        ),
        (
            // Held only in a thread's own table, beside a leader table of equal size.
            |f| {
                f.open(70, &f.host.dev.join("other0"));
                f.open_on_thread(70, 71, &f.host.dev.join("nvme1n1"));
            },
            |e| matches!(e, BindError::Identity(IdentityError::InUse(_))),
        ),
        (
            // Without a mount table the kernel's release is no evidence,
            // and the write-combining check outranks the in-use check.
            |f| fs::remove_file(f.host.proc.join("thread-self/mountinfo")).unwrap(),
            |e| {
                matches!(
                    e,
                    BindError::Wc(WcError::Kernel(KernelFault::ReleaseUnread { .. }))
                )
            },
        ),
        (
            |f| fs::remove_file(f.host.proc.join("swaps")).unwrap(),
            |e| matches!(e, BindError::Identity(IdentityError::Unverifiable("swaps"))),
        ),
        (
            |f| fs::remove_file(f.host.proc.join("sys/kernel/random/boot_id")).unwrap(),
            |e| matches!(e, BindError::Host),
        ),
        (
            |f| fs::remove_file(f.host.pci(BDF).join("driver")).unwrap(),
            |e| matches!(e, BindError::Changed),
        ),
    ];
    for (edit, expected) in refusals {
        let fixture = Fixture::new(4096);
        edit(&fixture);
        let binder = new_binder(&fixture);
        let refused = bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap_err();
        assert!(expected(&refused), "{refused:?}");
        assert!(untouched(&binder));
    }
    let fixture = Fixture::new(4096);
    fs::remove_file(fixture.host.proc.join("thread-self/mountinfo")).unwrap();
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("mounts")),
        "the in-use check without a mount table"
    );
}

#[test]
fn the_root_volume_s_id_is_refused_by_its_mounted_partition() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    assert!(matches!(
        bind_volume(&binder, "vol-0aaaaaaaaaaaaaaaaa", ALLOWLISTED),
        Err(BindError::Identity(IdentityError::InUse(device))) if device == "nvme0n1p1"
    ));
    assert!(untouched(&binder));
}

#[test]
fn the_owner_lock_serializes_bind_release_and_the_owner() {
    let fixture = Fixture::new(4096);
    let owner = OwnerLock::acquire(&fixture.state_dir()).unwrap();
    let binder = new_binder(&fixture);
    let locked = |result: Result<(), BindError>| matches!(result, Err(BindError::Lock(e)) if e.kind() == std::io::ErrorKind::WouldBlock);
    assert!(locked(bind_volume(&binder, VOLUME, ALLOWLISTED).map(drop)));
    drop(owner);
    bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    let owner = super::fixture::acquired_once_free(&fixture.state_dir()).unwrap();
    let record = mappings_path(&fixture.state_dir());
    let stands = || {
        (
            fs::read(&record).ok(),
            kernel_logs(&binder),
            observed(&fixture, BDF),
        )
    };
    let stood = stands();
    assert!(
        locked(binder.release(&[])),
        "release waits for the application to stop"
    );
    assert_eq!(
        stands(),
        stood,
        "the refused release keeps the record's bytes, the kernel's logs and the controller's driver"
    );
    assert!(stood.0.is_some(), "premise: the bind's record stands");
    drop(owner);
}

#[test]
fn release_restores_exactly_the_recorded_driver_and_override() {
    let fixture = Fixture::new(4096);
    fixture.file(
        &format!("sys/bus/pci/devices/{BDF}/driver_override"),
        "nvme\n",
    );
    let binder = new_binder(&fixture);
    let mappings = bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    assert_eq!(
        mappings.nvme.as_ref().unwrap().original_override.as_deref(),
        Some("nvme")
    );
    binder.kernel.fail.replace(Some("nvme/bind"));
    let Err(BindError::Step { state, .. }) = binder.release(&[]) else {
        panic!("a failed release step must report")
    };
    assert_eq!(
        (state.driver, state.driver_override.as_deref()),
        (None, Some("nvme")),
        "the actual state after the failure"
    );
    binder.kernel.group_opens.borrow_mut().clear();
    binder.release(&[]).unwrap();
    assert!(
        binder.kernel.group_opens.borrow().is_empty(),
        "an unbound device has no group to guard"
    );
    assert_eq!(
        observed(&fixture, BDF),
        (Some("nvme".into()), Some("nvme".into()))
    );
    assert!(!mappings_path(&fixture.state_dir()).exists());
    assert!(
        matches!(
            binder.release(&[]),
            Err(BindError::Mappings(MappingsError::Io(_)))
        ),
        "nothing left to release"
    );
}

#[test]
fn release_refuses_a_stale_record_or_a_device_it_did_not_bind() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    let record = mappings_path(&fixture.state_dir());
    aged(&record);
    let stood = (standing(&record), binder.kernel.writes.borrow().len());
    fixture.file("proc/sys/kernel/random/boot_id", "another-boot\n");
    assert!(matches!(
        binder.release(&[]),
        Err(BindError::EarlierBoot(EarlierBoot::BootId))
    ));
    assert_eq!(
        (standing(&record), binder.kernel.writes.borrow().len()),
        stood,
        "a release over a record of an earlier boot, on a host whose boot ID is not of the kernel's form, \
         refuses before any driver write and leaves the record's entry, time and bytes as they stood"
    );
    assert!(matches!(
        bind_volume(&binder, VOLUME, ALLOWLISTED),
        Err(BindError::AlreadyBound { .. })
    ));
    assert_eq!(
        (standing(&record), binder.kernel.writes.borrow().len()),
        stood,
        "a bind over that record refuses before any driver write and leaves it as it stood"
    );
    fixture.file("proc/sys/kernel/random/boot_id", &format!("{BOOT}\n"));
    // The recorded address now holds another device on another driver.
    fixture.file(&format!("sys/bus/pci/devices/{BDF}/device"), "0xec20\n");
    let writes = binder.kernel.writes.borrow().len();
    assert!(matches!(
        binder.release(&[]),
        Err(BindError::NotRecorded(_))
    ));
    assert_eq!(binder.kernel.writes.borrow().len(), writes);
    fixture.file(&format!("sys/bus/pci/devices/{BDF}/device"), "0x8061\n");
    let mut stale = Mappings::read(&mappings_path(&fixture.state_dir())).unwrap();
    stale.instance = "i-0fffffffffffffff0".into();
    fs::remove_file(mappings_path(&fixture.state_dir())).unwrap();
    stale.write(&mappings_path(&fixture.state_dir())).unwrap();
    assert!(matches!(
        binder.release(&[]),
        Err(BindError::Mappings(MappingsError::Instance))
    ));
}

pub(super) const PEERS: [Ipv4Addr; 2] = [Ipv4Addr::new(10, 0, 1, 9), Ipv4Addr::new(10, 0, 2, 7)];
pub(super) const SECONDARY_BDF: &str = "0000:00:07.0";
/// When `release` restores the fixture's ENI, it runs these commands in order.
pub(super) const ENI_REPLAY: [&str; 9] = [
    fake_links::VERSION,
    fake_links::LINKS,
    "ip link set dev if6 mtu 9001",
    "ip link set dev if6 up",
    "ip addr replace 10.0.1.5/24 brd 10.0.1.255 metric 1003 dev if6",
    ROUTE_READ[0],
    ROUTE_READ[1],
    ROUTE_READ[2],
    "ip route replace 10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 dev if6",
];

/// Binds the fixture's ENI, with the volume when `volume` is set.
pub(super) fn bind_eni<K: Kernel>(
    binder: &Binder<K>,
    volume: Option<&str>,
    metadata: &FakeMetadata,
) -> Result<Mappings, BindError> {
    let manifest = Fixture::manifest_of(&binder.host);
    let request = BindRequest {
        device: volume.map(DeviceRequest::ebs),
        eni: Some(EniRequest {
            id: ENI,
            peers: &PEERS,
            metadata,
        }),
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    };
    binder.bind(&request)
}

/// A fixture with a second, unrelated dataplane ENI, which no bind may touch.
pub(super) fn with_secondary() -> (Fixture, FakeMetadata) {
    with_secondary_under(&super::fixture::temp_base())
}

/// [`with_secondary`] with the fixture's tree under `base`.
pub(super) fn with_secondary_under(base: &Path) -> (Fixture, FakeMetadata) {
    let fixture = Fixture::under(base, 4096);
    fixture.netdev("ens7", SECONDARY_BDF, "0a:77:77:77:77:77", 0x1003);
    let metadata = FakeMetadata::new();
    let base = "network/interfaces/macs/";
    let mut paths = metadata.0.lock().unwrap();
    let listing = paths.get(base).unwrap().clone();
    paths.insert(base.into(), format!("{listing}0a:77:77:77:77:77/\n"));
    for (field, value) in [
        ("interface-id", "eni-0bbbbbbbbbbbbbbbb"),
        ("device-number", "2"),
        ("network-card", "0"),
        ("local-ipv4s", "10.0.1.7"),
        ("subnet-id", "subnet-0123"),
        ("subnet-ipv4-cidr-block", "10.0.1.0/24"),
    ] {
        paths.insert(format!("{base}0a:77:77:77:77:77/{field}"), value.into());
    }
    drop(paths);
    (fixture, metadata)
}

/// An owner binds its controller and its ENI, a client its ENI alone: each writes only its own devices' files and binds only their addresses, records the ENI's identity, network state, next hops and the checked modules, and leaves the primary and an unrelated ENI on `ena`.
#[test]
fn owner_and_client_bind_the_eni_and_record_it() {
    for volume in [Some(VOLUME), None] {
        let (fixture, metadata) = with_secondary();
        let binder = new_binder(&fixture);
        let mappings = bind_eni(&binder, volume, &metadata).unwrap();
        assert_eq!(
            Mappings::read(&mappings_path(&fixture.state_dir())).unwrap(),
            mappings
        );
        let binding = mappings.eni.as_ref().unwrap();
        let eni = &binding.eni;
        assert_eq!(
            (eni.id.as_str(), eni.bdf.as_str(), eni.netdev.as_str()),
            (ENI, ENI_BDF, "ens6")
        );
        assert_eq!(
            (
                binding.original_driver.as_str(),
                binding.original_override.as_deref()
            ),
            ("ena", None)
        );
        assert_eq!(
            binding.net.addresses,
            ["10.0.1.5/24 brd 10.0.1.255 metric 1003"]
        );
        assert_eq!(
            binding.next_hops,
            [
                (PEERS[0], [0x0a, 0, 0, 0, 1, 9]),
                (PEERS[1], [0x0a, 0, 0, 0, 1, 1])
            ]
        );
        assert_eq!(mappings.wc.modules[0].srcversion, SRCVERSION);
        assert_eq!(mappings.nvme.is_some(), volume.is_some());
        assert_eq!(
            observed(&fixture, ENI_BDF),
            (Some("vfio-pci".into()), Some("vfio-pci".into()))
        );
        let nvme_driver = if volume.is_some() { "vfio-pci" } else { "nvme" };
        assert_eq!(observed(&fixture, BDF).0.as_deref(), Some(nvme_driver));
        for untouched_eni in ["0000:00:05.0", SECONDARY_BDF] {
            assert_eq!(
                observed(&fixture, untouched_eni),
                (Some("ena".into()), None)
            );
        }
        for (path, value) in binder.kernel.writes.borrow().iter() {
            let names_in_value = path.ends_with("vfio-pci/bind")
                || path.ends_with("nvme/unbind")
                || path.ends_with("ena/unbind");
            assert!(
                path.contains(ENI_BDF) || path.contains(BDF) || names_in_value,
                "{path}"
            );
            if names_in_value {
                assert!(
                    value == ENI_BDF || value == BDF,
                    "binds and unbinds only its own devices: {value}"
                );
            }
        }
    }
}

/// Requests without a device or an ENI without peers, unapproved modules,
/// a refused ENI identity and an unresolved next hop all refuse before any
/// driver write and leave no record; the controller stays on `nvme`.
#[test]
fn refusals_before_the_record_touch_nothing() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    stale_gateway(&fixture);
    let manifest = Fixture::manifest_of(&fixture.host);
    let metadata = FakeMetadata::new();
    let eni = |peers: &'static [Ipv4Addr]| EniRequest {
        id: ENI,
        peers,
        metadata: &metadata,
    };
    let request = |volume: Option<&'static str>, eni| BindRequest {
        device: volume.map(DeviceRequest::ebs),
        eni,
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    };
    for refused in [request(None, None), request(None, Some(eni(&[])))] {
        assert!(matches!(binder.bind(&refused), Err(BindError::Request)));
    }
    let crowded: Vec<Ipv4Addr> = (0..=u16::MAX as u32)
        .map(|at| Ipv4Addr::from(0x0a00_0000 + at))
        .collect();
    let refused = BindRequest {
        device: None,
        eni: Some(EniRequest {
            id: ENI,
            peers: &crowded,
            metadata: &metadata,
        }),
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    };
    assert!(
        matches!(binder.bind(&refused), Err(BindError::Request)),
        "a peer list of {} is one more than the key ring counts",
        crowded.len()
    );
    let mut unapproved = manifest.clone();
    unapproved.modules[0].sha256 = "00".repeat(32);
    let refused = BindRequest {
        wc: &unapproved,
        others: &[],
        ..request(Some(VOLUME), Some(eni(&PEERS)))
    };
    assert!(matches!(
        binder.bind(&refused),
        Err(BindError::Wc(WcError::Module(_)))
    ));
    let primary = FakeMetadata::new();
    primary.0.lock().unwrap().insert(
        "network/interfaces/macs/0a:11:22:33:44:55/device-number".into(),
        "0".into(),
    );
    assert!(matches!(
        bind_eni(&binder, Some(VOLUME), &primary),
        Err(BindError::Eni(EniError::Primary))
    ));
    assert!(
        neighbors_untouched(&binder),
        "refusals before the next hops change no neighbor entry"
    );
    fs::write(
        fixture.root.join("neigh/ens6"),
        neighbor_entry("10.0.1.9", Some("0a:00:00:00:01:09"), "REACHABLE"),
    )
    .unwrap();
    assert!(matches!(
        bind_eni(&binder, Some(VOLUME), &metadata),
        Err(BindError::Eni(EniError::NextHop(_)))
    ));
    assert!(untouched(&binder));
    assert!(!mappings_path(&fixture.state_dir()).exists());
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("nvme"));
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
}

/// Every ENI step forced to fail, for an owner and a client, and a bind the
/// kernel accepts without acting on, restores each moved device to its
/// recorded driver and override and removes the record; a device that
/// changed between the checks, or a module reloaded between them, also
/// refuses with nothing left moved.
#[test]
fn every_failed_eni_step_restores_the_moved_devices() {
    let cases: [(Option<&str>, Option<&'static str>, Option<&'static str>); 6] = [
        (Some(VOLUME), Some("0000:00:06.0/driver_override"), None),
        (Some(VOLUME), Some("ena/unbind=0000:00:06.0"), None),
        (None, Some("0000:00:06.0/driver_override"), None),
        (None, Some("ena/unbind=0000:00:06.0"), None),
        (None, Some("vfio-pci/bind"), None),
        (None, None, Some("vfio-pci/bind")),
    ];
    for (volume, fail, ignore) in cases {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        binder.kernel.fail.replace(fail);
        binder.kernel.ignore.replace(ignore);
        let Err(BindError::Step { state, .. }) = bind_eni(&binder, volume, &FakeMetadata::new())
        else {
            panic!("{fail:?} {ignore:?} must fail the bind");
        };
        assert_eq!(state.bdf, ENI_BDF, "{fail:?}");
        assert_eq!(observed(&fixture, BDF), (Some("nvme".into()), None));
        assert_eq!(observed(&fixture, ENI_BDF), (Some("ena".into()), None));
        assert!(!mappings_path(&fixture.state_dir()).exists(), "{fail:?}");
    }
    // The ENI's metadata changes between the two checks.
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let metadata = FakeMetadata::new();
    let manifest = Fixture::manifest_of(&fixture.host);
    struct Shifting<'m>(&'m FakeMetadata, std::sync::atomic::AtomicU32);
    impl super::metadata::Metadata for Shifting<'_> {
        fn get(&self, path: &str) -> std::io::Result<String> {
            let order = std::sync::atomic::Ordering::Relaxed;
            if path.ends_with("subnet-id") && self.1.fetch_add(1, order) > 0 {
                return Ok("subnet-0999".into());
            }
            self.0.get(path)
        }
    }
    let shifting = Shifting(&metadata, std::sync::atomic::AtomicU32::new(0));
    let request = BindRequest {
        device: Some(DeviceRequest::ebs(VOLUME)),
        eni: Some(EniRequest {
            id: ENI,
            peers: &PEERS,
            metadata: &shifting,
        }),
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    };
    assert!(
        matches!(binder.bind(&request), Err(BindError::Changed)),
        "a changed ENI refuses"
    );
    assert_eq!(
        observed(&fixture, BDF),
        (Some("nvme".into()), None),
        "the moved controller is restored"
    );
    assert_eq!(observed(&fixture, ENI_BDF), (Some("ena".into()), None));
    assert!(!mappings_path(&fixture.state_dir()).exists());
    // A module reloaded between the checks refuses the move.
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let reloading = FakeMetadata::new();
    let root = fixture.root.clone();
    struct Reload<'m>(&'m FakeMetadata, std::path::PathBuf);
    impl super::metadata::Metadata for Reload<'_> {
        fn get(&self, path: &str) -> std::io::Result<String> {
            if path.ends_with("subnet-ipv4-cidr-block") {
                fs::write(self.1.join("sys/module/vfio_pci/srcversion"), "RELOADED\n").unwrap();
            }
            self.0.get(path)
        }
    }
    let reload = Reload(&reloading, root);
    let manifest = Fixture::manifest_of(&fixture.host);
    let request = BindRequest {
        device: None,
        eni: Some(EniRequest {
            id: ENI,
            peers: &PEERS,
            metadata: &reload,
        }),
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    };
    assert!(matches!(
        binder.bind(&request),
        Err(BindError::Wc(WcError::Loaded(_)))
    ));
    assert_eq!(observed(&fixture, ENI_BDF), (Some("ena".into()), None));
}

/// A bind that dies after the ENI's unbind leaves a record release restores, network state included.
#[test]
fn an_eni_bind_that_dies_midway_leaves_a_record_release_restores() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    binder.kernel.fail.replace(Some("vfio-pci/bind"));
    binder.kernel.ignore.replace(Some("ena/bind"));
    assert!(matches!(
        bind_eni(&binder, None, &FakeMetadata::new()),
        Err(BindError::Unrestored(_))
    ));
    assert_eq!(observed(&fixture, ENI_BDF), (None, None));
    assert!(mappings_path(&fixture.state_dir()).exists());
    binder.kernel.ignore.replace(None);
    binder.release(&[]).unwrap();
    assert_eq!(observed(&fixture, ENI_BDF), (Some("ena".into()), None));
    assert!(!mappings_path(&fixture.state_dir()).exists());
}

/// Release refuses while the ENI's VFIO group file does not open, then returns the
/// ENI to `ena` with its recorded override, finds its device again by MAC,
/// and restores its link, addresses and routes; it refuses an address whose
/// PCI identity is no longer an ENA's, and keeps the record when the ENI's
/// device never returns.
#[test]
fn release_restores_the_eni_and_its_network_state() {
    let fixture = Fixture::new(4096);
    fixture.file(
        &format!("sys/bus/pci/devices/{ENI_BDF}/driver_override"),
        "ena\n",
    );
    let binder = new_binder(&fixture);
    let mappings = bind_eni(&binder, Some(VOLUME), &FakeMetadata::new()).unwrap();
    assert_eq!(
        mappings.eni.unwrap().original_override.as_deref(),
        Some("ena")
    );
    let (writes, runs) = (
        binder.kernel.writes.borrow().len(),
        binder.kernel.runs.borrow().len(),
    );
    let group_file = fixture
        .host
        .dev
        .join(format!("vfio/noiommu-{}", group_of(ENI_BDF)));
    fixture.hold(&group_file);
    assert!(matches!(binder.release(&[]), Err(BindError::VfioInUse)));
    assert_eq!(binder.kernel.writes.borrow().len(), writes);
    assert_eq!(binder.kernel.runs.borrow().len(), runs);
    fixture.unhold(&group_file);
    fixture.file(&format!("sys/bus/pci/devices/{ENI_BDF}/device"), "0x8061\n");
    assert!(matches!(
        binder.release(&[]),
        Err(BindError::NotRecorded(_))
    ));
    fixture.file(&format!("sys/bus/pci/devices/{ENI_BDF}/device"), "0xec21\n");
    binder.kernel.runs.borrow_mut().clear();
    binder.release(&[]).unwrap();
    assert_eq!(
        observed(&fixture, ENI_BDF),
        (Some("ena".into()), Some("ena".into()))
    );
    assert_eq!(observed(&fixture, BDF), (Some("nvme".into()), None));
    assert_eq!(*binder.kernel.runs.borrow(), ENI_REPLAY);
    assert!(!mappings_path(&fixture.state_dir()).exists());

    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, None, &FakeMetadata::new()).unwrap();
    // A second bind of the ENI alone refuses, and its text names no volume.
    let refusal = bind_eni(&binder, None, &FakeMetadata::new()).unwrap_err();
    assert_eq!(
        refusal.to_string(),
        format!(
            "AlreadyBound: a mappings record exists in {:?}; the requested bind was not performed",
            fixture.state_dir()
        )
    );
    assert!(matches!(
        refusal,
        BindError::AlreadyBound {
            requested_volume: None,
            ..
        }
    ));
    fs::remove_dir_all(fixture.root.join("sys/class/net/ens6")).unwrap();
    binder.kernel.runs.borrow_mut().clear();
    assert!(matches!(binder.release(&[]), Err(BindError::Network(_))));
    assert_eq!(
        *binder.kernel.runs.borrow(),
        [fake_links::VERSION],
        "no network change without the device"
    );
    assert!(mappings_path(&fixture.state_dir()).exists());
}

/// A client binds its ENI while another state directory's controller already sits on `vfio-pci`, with no module loaded or unloaded.
#[test]
fn a_client_binds_beside_a_bound_controller() {
    let fixture = Fixture::new(4096);
    bind_volume(&new_binder(&fixture), VOLUME, ALLOWLISTED).unwrap();
    let client = Binder {
        state_dir: fixture.root.join("client"),
        ..new_binder(&fixture)
    };
    owner_dir(&client.state_dir).unwrap();
    bind_eni(&client, None, &FakeMetadata::new()).unwrap();
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("vfio-pci"));
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("vfio-pci"));
    assert!(
        !client
            .kernel
            .runs
            .borrow()
            .iter()
            .any(|run| run.contains("modprobe") || run.contains("rmmod"))
    );
}

/// An unapproved module refuses before any driver write or record, and an
/// approved one is recorded with the binding; no write touches a module or
/// a driver's ID table.
#[test]
fn the_write_combining_check_gates_the_bind() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let manifest = Fixture::manifest_of(&fixture.host);
    let mut unapproved = manifest.clone();
    unapproved.modules[0].sha256 = "00".repeat(32);
    assert!(matches!(
        binder.bind(&BindRequest {
            device: Some(DeviceRequest::ebs(VOLUME)),
            eni: None,
            posture: ALLOWLISTED,
            wc: &unapproved,
            others: &[],
        }),
        Err(BindError::Wc(WcError::Module(_)))
    ));
    assert!(untouched(&binder));
    assert!(!mappings_path(&fixture.state_dir()).exists());
    // An approved configuration that also builds iommufd refuses too.
    let iommufd = Fixture::new(4096);
    iommufd.file(
        &format!("boot/config-{RELEASE}"),
        &CONFIG.replace("# CONFIG_IOMMUFD is not set", "CONFIG_IOMMUFD=y"),
    );
    let iommufd_binder = new_binder(&iommufd);
    assert!(matches!(
        bind_volume(&iommufd_binder, VOLUME, ALLOWLISTED),
        Err(BindError::Wc(WcError::Interface("CONFIG_IOMMUFD")))
    ));
    assert!(untouched(&iommufd_binder));
    let mappings = bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    assert_eq!(mappings.wc, manifest);
    for (path, _) in binder.kernel.writes.borrow().iter() {
        assert!(
            !path.starts_with("module/")
                && !path.ends_with("new_id")
                && !path.ends_with("remove_id"),
            "no module or driver-table write: {path}"
        );
    }
}

/// A failed network step during release keeps the record while the controller's restore still runs, and a retry completes once the step succeeds.
#[test]
fn a_failed_network_step_keeps_the_record_for_a_retry() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, Some(VOLUME), &FakeMetadata::new()).unwrap();
    let step = "ip addr replace 10.0.1.5/24 brd 10.0.1.255 metric 1003 dev if6".to_owned();
    binder
        .kernel
        .outputs
        .borrow_mut()
        .insert(step.clone(), None);
    assert!(matches!(
        binder.release(&[]),
        Err(BindError::Step {
            step: "network",
            ..
        })
    ));
    assert!(mappings_path(&fixture.state_dir()).exists());
    assert_eq!(
        observed(&fixture, BDF),
        (Some("nvme".into()), None),
        "the controller restored"
    );
    binder.kernel.outputs.borrow_mut().remove(&step);
    binder.kernel.group_opens.borrow_mut().clear();
    binder.release(&[]).unwrap();
    assert!(!mappings_path(&fixture.state_dir()).exists());
    assert!(
        binder.kernel.group_opens.borrow().is_empty(),
        "release opens a group guard only for devices on vfio-pci"
    );
}

#[test]
fn a_release_over_a_record_of_format_5_restores_each_recorded_device_and_removes_the_record() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let written = bind_eni(&binder, Some(VOLUME), &FakeMetadata::new()).unwrap();
    let record = mappings_path(&fixture.state_dir());
    let text = fs::read_to_string(&record).unwrap();
    assert!(text.starts_with("format=5\n"), "the writer's format line");
    let read = Mappings::read(&record).unwrap();
    assert_eq!(read, written);
    assert!(read.marks.nvme.is_some() && read.marks.eni.is_some());
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("vfio-pci"));
    binder.release(&[]).unwrap();
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("nvme"));
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
    assert!(!record.exists());
}

/// Release waits through settling intervals for the ENI's device to return under its MAC before restoring its network state.
#[test]
fn release_waits_for_the_eni_device_to_return() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, None, &FakeMetadata::new()).unwrap();
    let net = fixture.root.join("sys/class/net/ens6");
    let saved = fixture.root.join("ens6-away");
    fs::rename(&net, &saved).unwrap();
    let (back, from) = (net.clone(), saved.clone());
    binder.kernel.on_settle.borrow_mut().extend([
        Box::new(|| {}) as Box<dyn FnOnce()>,
        Box::new(move || fs::rename(&from, &back).unwrap()),
    ]);
    binder.kernel.runs.borrow_mut().clear();
    binder.release(&[]).unwrap();
    assert!(
        binder.kernel.on_settle.borrow().is_empty(),
        "two intervals passed"
    );
    assert_eq!(binder.kernel.runs.borrow()[3], "ip link set dev if6 up");
}

#[test]
fn release_restores_a_recorded_down_link() {
    let fixture = Fixture::new(4096);
    fixture.file("sys/class/net/ens6/flags", "0x1002\n");
    let binder = new_binder(&fixture);
    bind_eni(&binder, None, &FakeMetadata::new()).unwrap();
    binder.kernel.runs.borrow_mut().clear();
    binder.release(&[]).unwrap();
    assert_eq!(binder.kernel.runs.borrow()[3], "ip link set dev if6 down");
}

/// An ENI enslaved to a bond, bridge or VRF refuses before any write, since release replays no master membership.
#[test]
fn an_enslaved_eni_refuses() {
    let fixture = Fixture::new(4096);
    std::os::unix::fs::symlink(
        fixture.root.join("sys/class/net/ens5"),
        fixture.root.join("sys/class/net/ens6/master"),
    )
    .unwrap();
    let binder = new_binder(&fixture);
    assert!(matches!(
        bind_eni(&binder, None, &FakeMetadata::new()),
        Err(BindError::Eni(EniError::Unverifiable("master")))
    ));
    assert!(untouched(&binder));
    assert!(!mappings_path(&fixture.state_dir()).exists());
}

/// Two state directories naming the same ENI bind it once: the second bind finds it off `ena` and writes nothing, and an address that no longer holds an ENA refuses release with nothing restored.
#[test]
fn a_second_directory_cannot_take_a_bound_eni() {
    let fixture = Fixture::new(4096);
    let first = new_binder(&fixture);
    bind_eni(&first, None, &FakeMetadata::new()).unwrap();
    let second = Binder {
        state_dir: fixture.root.join("second"),
        ..new_binder(&fixture)
    };
    owner_dir(&second.state_dir).unwrap();
    assert!(matches!(
        bind_eni(&second, None, &FakeMetadata::new()),
        Err(BindError::Eni(EniError::NotFound | EniError::NotEna))
    ));
    assert!(untouched(&second));
    fixture.file(&format!("sys/bus/pci/devices/{ENI_BDF}/device"), "0x8061\n");
    let (writes, runs) = (
        first.kernel.writes.borrow().len(),
        first.kernel.runs.borrow().len(),
    );
    assert!(matches!(first.release(&[]), Err(BindError::NotRecorded(_))));
    assert_eq!(first.kernel.writes.borrow().len(), writes);
    assert_eq!(first.kernel.runs.borrow().len(), runs);
}

/// Two owners on one host bind through their own state directories while the
/// first owner runs, holding its lock and its devices' VFIO groups: each
/// binds its own volume and ENI under its own lock, and releasing one owner
/// restores only its devices and leaves the other's bound and in use. A
/// controller or ENI already on `vfio-pci` refuses, and the first owner's
/// release waits for its own groups to close.
#[test]
fn two_owner_directories_bind_and_release_independently() {
    let (fixture, metadata) = with_secondary();
    fixture.controller("nvme2", "0000:00:1e.0", "vol0bbbbbbbbbbbbbbbbb", 4096);
    let first = new_binder(&fixture);
    bind_eni(&first, Some(VOLUME), &metadata).unwrap();
    let running = super::fixture::acquired_once_free(&fixture.state_dir()).unwrap();
    let vfio = |bdf| {
        fixture
            .host
            .dev
            .join(format!("vfio/noiommu-{}", group_of(bdf)))
    };
    fixture.hold(&vfio(BDF));
    fixture.hold(&vfio(ENI_BDF));
    let second = Binder {
        state_dir: fixture.root.join("owner-2"),
        ..new_binder(&fixture)
    };
    owner_dir(&second.state_dir).unwrap();
    fixture.neighbor(
        "ens7",
        &neighbor_entry("10.0.1.9", Some("0a:00:00:00:01:09"), "REACHABLE"),
    );
    fixture.neighbor(
        "ens7",
        &neighbor_entry("10.0.1.1", Some("0a:00:00:00:01:01"), "REACHABLE"),
    );
    let manifest = Fixture::manifest_of(&fixture.host);
    let peers = [PEERS[0]];
    let request = |volume| BindRequest {
        device: Some(DeviceRequest::ebs(volume)),
        eni: Some(EniRequest {
            id: "eni-0bbbbbbbbbbbbbbbb",
            peers: &peers,
            metadata: &metadata,
        }),
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    };
    assert!(
        matches!(second.bind(&request(VOLUME)), Err(BindError::Changed)),
        "the first owner's controller is already on vfio-pci"
    );
    second.bind(&request("vol-0bbbbbbbbbbbbbbbbb")).unwrap();
    for bdf in [BDF, ENI_BDF, "0000:00:1e.0", SECONDARY_BDF] {
        assert_eq!(
            observed(&fixture, bdf).0.as_deref(),
            Some("vfio-pci"),
            "{bdf}"
        );
    }
    assert!(
        matches!(first.release(&[]), Err(BindError::Lock(_))),
        "the running owner's lock holds its directory"
    );
    second.kernel.group_opens.borrow_mut().clear();
    second.release(&[]).unwrap();
    let opened: Vec<_> = second
        .kernel
        .group_opens
        .borrow()
        .iter()
        .map(|(path, _)| path.clone())
        .collect();
    assert_eq!(
        opened,
        [vfio("0000:00:1e.0"), vfio(SECONDARY_BDF)],
        "the second owner guards only its own groups"
    );
    for bdf in ["0000:00:1e.0", SECONDARY_BDF] {
        assert_eq!(
            observed(&fixture, bdf).0.as_deref(),
            Some(if bdf == SECONDARY_BDF { "ena" } else { "nvme" })
        );
    }
    for bdf in [BDF, ENI_BDF] {
        assert_eq!(
            observed(&fixture, bdf).0.as_deref(),
            Some("vfio-pci"),
            "the first owner stays bound"
        );
    }
    drop(running);
    assert!(matches!(first.release(&[]), Err(BindError::VfioInUse)));
    for bdf in [BDF, ENI_BDF] {
        fixture.unhold(&vfio(bdf));
    }
    first.release(&[]).unwrap();
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("nvme"));
}

/// A controller or ENI another owner's state directory records refuses
/// before this bind writes anything, and so does a given directory that is
/// missing, is not a directory, or holds an unreadable record.
/// The binder returns `Mappings` when another owner's record path is a
/// symbolic link, whether it names a record of the requested controller or
/// nothing.
#[test]
fn a_device_another_owner_records_refuses() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let metadata = FakeMetadata::new();
    bind_eni(&binder, Some(VOLUME), &metadata).unwrap();
    let other = fixture.root.join("owner-2");
    owner_dir(&other).unwrap();
    fs::copy(mappings_path(&fixture.state_dir()), mappings_path(&other)).unwrap();
    binder.release(&[]).unwrap();
    let eni_owner = fixture.root.join("owner-5");
    owner_dir(&eni_owner).unwrap();
    bind_eni(&binder, None, &metadata).unwrap();
    fs::copy(
        mappings_path(&fixture.state_dir()),
        mappings_path(&eni_owner),
    )
    .unwrap();
    binder.release(&[]).unwrap();
    let garbled = fixture.root.join("owner-3");
    owner_dir(&garbled).unwrap();
    fs::write(mappings_path(&garbled), "not a record\n").unwrap();
    let oversized = fixture.root.join("owner-6");
    owner_dir(&oversized).unwrap();
    {
        use std::io::Write;
        let mut file = fs::File::create(mappings_path(&oversized)).unwrap();
        file.write_all(b"format=4\n").unwrap();
        let line = format!("nvme.bdf={BDF}\n");
        let lines = usize::try_from(MAPPINGS_BYTES).unwrap() / line.len() + 1;
        for _ in 0..lines {
            file.write_all(line.as_bytes()).unwrap();
        }
    }
    let linked = fixture.root.join("owner-7");
    owner_dir(&linked).unwrap();
    symlink(mappings_path(&other), mappings_path(&linked)).unwrap();
    let dangling = fixture.root.join("owner-8");
    owner_dir(&dangling).unwrap();
    symlink(fixture.root.join("no-record"), mappings_path(&dangling)).unwrap();
    let linked_elsewhere = fixture.root.join("owner-9");
    owner_dir(&linked_elsewhere).unwrap();
    symlink(mappings_path(&eni_owner), mappings_path(&linked_elsewhere)).unwrap();
    let holds_a_directory = fixture.root.join("owner-10");
    owner_dir(mappings_path(&holds_a_directory)).unwrap();
    let holds_a_fifo = fixture.root.join("owner-11");
    owner_dir(&holds_a_fifo).unwrap();
    let _fifo_ends = held_fifo(&mappings_path(&holds_a_fifo));
    let holds_no_utf8 = fixture.root.join("owner-12");
    owner_dir(&holds_no_utf8).unwrap();
    let record = bounded_record(&mappings_path(&other)).unwrap();
    let no_utf8 = not_utf8(&record).expect("premise: the record holds an ENI's subnet line");
    assert!(
        record
            .windows(BDF.len())
            .any(|window| window == BDF.as_bytes())
    );
    fs::write(mappings_path(&holds_no_utf8), no_utf8).unwrap();
    let any: fn(&MappingsError) -> bool = |_| true;
    let at_the_link: fn(&MappingsError) -> bool = refused_at_the_link;
    let as_invalid_data: fn(&MappingsError) -> bool = refused_as_invalid_data;
    let manifest = Fixture::manifest_of(&fixture.host);
    let writes = binder.kernel.writes.borrow().len();
    stale_gateway(&fixture);
    binder.kernel.solicits.borrow_mut().clear();
    binder.kernel.runs.borrow_mut().clear();
    let eni = EniRequest {
        id: ENI,
        peers: &PEERS,
        metadata: &metadata,
    };
    let cases = [
        (Some(VOLUME), None, vec![other.clone()], Some(BDF), any),
        (None, Some(eni), vec![other.clone()], Some(ENI_BDF), any),
        (Some(VOLUME), Some(eni), vec![eni_owner], Some(ENI_BDF), any),
        (
            Some(VOLUME),
            None,
            vec![fixture.root.join("owner-4")],
            None,
            any,
        ),
        (Some(VOLUME), None, vec![garbled], None, any),
        (Some(VOLUME), None, vec![mappings_path(&other)], None, any),
        (Some(VOLUME), None, vec![linked], None, at_the_link),
        (Some(VOLUME), None, vec![dangling], None, at_the_link),
        (
            Some(VOLUME),
            None,
            vec![linked_elsewhere],
            None,
            at_the_link,
        ),
        (
            Some(VOLUME),
            None,
            vec![holds_a_directory],
            None,
            as_invalid_data,
        ),
        (
            Some(VOLUME),
            None,
            vec![holds_a_fifo],
            None,
            as_invalid_data,
        ),
        (
            Some(VOLUME),
            None,
            vec![holds_no_utf8],
            None,
            as_invalid_data,
        ),
    ];
    let mut missed = Vec::new();
    for (volume, eni, others, recorded, refusal) in cases {
        let refused = binder.bind(&BindRequest {
            device: volume.map(DeviceRequest::ebs),
            eni,
            posture: ALLOWLISTED,
            wc: &manifest,
            others: &others,
        });
        let recorded_here = mappings_path(&fixture.state_dir()).exists();
        match (refused, recorded) {
            (Err(BindError::OtherOwner { bdf, state_dir, .. }), Some(expected))
                if (bdf.as_str(), &state_dir) == (expected, &others[0]) && !recorded_here => {}
            (Err(BindError::Mappings(ref error)), None) if !recorded_here && refusal(error) => {}
            (unexpected, _) => {
                missed.push(format!("{others:?}: {unexpected:?}"));
                if recorded_here {
                    missed.push(format!("{others:?}: release {:?}", binder.release(&[])));
                }
            }
        }
    }
    assert!(missed.is_empty(), "{missed:#?}");
    let refused = binder.bind(&BindRequest {
        device: Some(DeviceRequest::ebs(VOLUME)),
        eni: None,
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[oversized],
    });
    assert!(
        matches!(
            refused,
            Err(BindError::Mappings(MappingsError::Io(ref error)))
                if error.kind() == std::io::ErrorKind::InvalidData
        ),
        "a record over the byte bound refuses before its parse: {refused:?}"
    );
    assert!(!mappings_path(&fixture.state_dir()).exists());
    assert_eq!(binder.kernel.writes.borrow().len(), writes, "nothing moved");
    assert!(
        neighbors_untouched(&binder),
        "no neighbor of another owner's ENI is refreshed"
    );
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("nvme"));
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
}

fn refused_at_the_link(error: &MappingsError) -> bool {
    matches!(error, MappingsError::Io(error) if error.raw_os_error() == Some(libc::ELOOP))
}

fn refused_as_invalid_data(error: &MappingsError) -> bool {
    matches!(error, MappingsError::Io(error) if error.kind() == io::ErrorKind::InvalidData)
}

/// Holding the returned file keeps a writer on the FIFO at `path`, so a blocking open of it for reading
/// returns at once.
fn held_fifo(path: &Path) -> fs::File {
    use std::os::unix::fs::OpenOptionsExt;
    make_fifo(path);
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .unwrap()
}

pub(super) fn not_utf8(record: &[u8]) -> Option<Vec<u8>> {
    let key = b"\neni.subnet=";
    let line = record.windows(key.len()).position(|window| window == key)? + 1;
    let end = line + record[line..].iter().position(|byte| *byte == b'\n')?;
    let mut bytes = record.to_vec();
    bytes.insert(end, 0xFF);
    Some(bytes)
}

fn bounded_record(path: &Path) -> Option<Vec<u8>> {
    Mappings::read_bytes(path, MAPPINGS_BYTES, |_| true).ok()
}

pub(super) fn kernel_logs(binder: &Binder<FakeKernel>) -> [usize; 4] {
    [
        binder.kernel.writes.borrow().len(),
        binder.kernel.runs.borrow().len(),
        binder.kernel.solicits.borrow().len(),
        binder.kernel.group_opens.borrow().len(),
    ]
}

#[test]
fn a_release_refuses_a_link_a_directory_a_fifo_and_a_non_utf8_file_at_another_owner_s_record_name_with_no_write()
 {
    use std::os::unix::fs::FileTypeExt;
    enum Planted {
        Link(std::path::PathBuf, bool),
        Directory,
        Fifo,
        NotUtf8,
    }
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, None, &FakeMetadata::new()).unwrap();
    let own = mappings_path(&fixture.state_dir());
    let record = bounded_record(&own).expect("premise: the bind wrote a regular record");
    let other = fixture.root.join("owner-2");
    owner_dir(&other).unwrap();
    fs::write(mappings_path(&other), &record).unwrap();
    let no_utf8 = not_utf8(&record).expect("premise: the record holds the ENI's subnet line");
    let rows = [
        ("owner-7", Planted::Link(mappings_path(&other), true)),
        (
            "owner-8",
            Planted::Link(fixture.root.join("no-record"), false),
        ),
        ("owner-9", Planted::Directory),
        ("owner-10", Planted::Fifo),
        ("owner-11", Planted::NotUtf8),
    ];
    let before = kernel_logs(&binder);
    let mut missed = Vec::new();
    for (name, planted) in rows {
        let others = fixture.root.join(name);
        owner_dir(&others).unwrap();
        let entry = mappings_path(&others);
        let fifo_ends = match &planted {
            Planted::Link(target, _) => symlink(target, &entry).map(|()| None),
            Planted::Directory => fs::create_dir(&entry).map(|()| None),
            Planted::Fifo => Ok(Some(held_fifo(&entry))),
            Planted::NotUtf8 => fs::write(&entry, &no_utf8).map(|()| None),
        }
        .unwrap();
        let refused = binder.release(std::slice::from_ref(&others));
        drop(fifo_ends);
        let as_expected = match (&refused, &planted) {
            (Err(BindError::Mappings(error)), Planted::Link(..)) => refused_at_the_link(error),
            (Err(BindError::Mappings(error)), _) => refused_as_invalid_data(error),
            _ => false,
        };
        let kept = bounded_record(&own).as_deref() == Some(record.as_slice());
        let logs = kernel_logs(&binder);
        let driver = observed(&fixture, ENI_BDF).0;
        let device_lock_free =
            super::fixture::device_acquired_once_free(&fixture.device_locks(), ENI_BDF).is_ok();
        let owner_lock_free = super::fixture::acquired_once_free(&fixture.state_dir()).is_ok();
        let meta = fs::symlink_metadata(&entry);
        let as_planted = match &planted {
            Planted::Link(target, live) => {
                let link_as_planted = fs::read_link(&entry)
                    .is_ok_and(|planted| planted.as_os_str() == target.as_os_str());
                let target_as_planted = if *live {
                    fs::symlink_metadata(target).is_ok_and(|meta| meta.is_file())
                        && bounded_record(target).as_deref() == Some(record.as_slice())
                } else {
                    fs::symlink_metadata(target)
                        .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
                };
                link_as_planted && target_as_planted
            }
            Planted::Directory => meta.is_ok_and(|meta| meta.is_dir()),
            Planted::Fifo => meta.is_ok_and(|meta| meta.file_type().is_fifo()),
            Planted::NotUtf8 => {
                meta.is_ok_and(|meta| meta.is_file())
                    && bounded_record(&entry).as_deref() == Some(no_utf8.as_slice())
            }
        };
        if !(as_expected
            && kept
            && logs == before
            && driver.as_deref() == Some("vfio-pci")
            && device_lock_free
            && owner_lock_free
            && as_planted)
        {
            missed.push(format!(
                "{others:?}: {refused:?}, record kept {kept}, kernel logs {logs:?} against {before:?}, driver {driver:?}, device lock free {device_lock_free}, owner lock free {owner_lock_free}, entry and a link's target as planted {as_planted}"
            ));
        }
        if !kept {
            missed.push(format!(
                "{others:?}: the release's own record is gone, so no later row runs"
            ));
            break;
        }
    }
    assert!(
        missed.is_empty(),
        "a release refuses a link at another owner's record name with Mappings(Io(ELOOP)) and a directory, a FIFO and a file that is no UTF-8 there with Mappings(Io(InvalidData)), keeps its own record, the entry and a link's target, writes nothing and frees its locks: {missed:#?}"
    );
    binder.release(&[]).unwrap();
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
}

#[test]
fn an_entry_standing_where_the_reader_found_no_record_refuses_the_bind() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let other = fixture.root.join("owner-2");
    owner_dir(&other).unwrap();
    let quiet = fixture.root.join("owner-3");
    owner_dir(&quiet).unwrap();
    let alias = fixture.root.join("owner-2-alias");
    symlink(&other, &alias).unwrap();
    let listed = [fixture.state_dir(), alias.clone(), quiet];
    let manifest = Fixture::manifest_of(&fixture.host);
    let metadata = FakeMetadata::new();
    let moved = fixture.root.join("owner-2-moved");
    let mut seen = Vec::new();
    for act in [
        "nothing",
        "entry",
        "dangling link",
        "not a directory",
        "directory replaced",
        "directory aside",
    ] {
        let runs = std::rc::Rc::new(std::cell::Cell::new(0_usize));
        let (counted, dir, aside) = (std::rc::Rc::clone(&runs), other.clone(), moved.clone());
        let ahead = super::replay_control::ahead_of("confirmAbsent", move || {
            counted.set(counted.get() + 1);
            match act {
                "entry" => fs::write(mappings_path(&dir), "format=4\n").unwrap(),
                "dangling link" => symlink(aside.join("no-record"), mappings_path(&dir)).unwrap(),
                "not a directory" => {
                    fs::rename(&dir, &aside).unwrap();
                    fs::write(&dir, "a file\n").unwrap();
                }
                "directory replaced" => {
                    fs::rename(&dir, dir.with_file_name("owner-2-replaced")).unwrap();
                    owner_dir(&dir).unwrap();
                }
                "directory aside" => fs::rename(&dir, dir.with_file_name("owner-2-aside")).unwrap(),
                _ => {}
            }
        });
        let writes = binder.kernel.writes.borrow().len();
        let result = binder.bind(&request(false, true, &metadata, &manifest, &listed));
        drop(ahead);
        let wrote = binder.kernel.writes.borrow().len() != writes;
        let recorded = mappings_path(&fixture.state_dir()).exists();
        let driver = observed(&fixture, ENI_BDF).0;
        seen.push((
            act,
            runs.get(),
            refusal_of(&result),
            wrote,
            recorded,
            driver,
        ));
        if recorded {
            binder.release(&[]).unwrap();
        }
        match act {
            "entry" | "dangling link" => fs::remove_file(mappings_path(&other)).unwrap(),
            "not a directory" => {
                fs::remove_file(&other).unwrap();
                fs::rename(&moved, &other).unwrap();
            }
            _ => {}
        }
    }
    let refused = |refusal: &str| (refusal.to_owned(), false, false, Some("ena".to_owned()));
    let changed = record_changed(&alias);
    let expected = [
        (
            "nothing",
            ("Ok".to_owned(), true, true, Some("vfio-pci".to_owned())),
        ),
        ("entry", refused(&changed)),
        ("dangling link", refused(&changed)),
        (
            "not a directory",
            refused(&format!("Io(errno {})", libc::ENOTDIR)),
        ),
        ("directory replaced", refused("Format(state directory)")),
        ("directory aside", refused("Io(NotFound)")),
    ]
    .map(|(act, (refusal, wrote, recorded, driver))| (act, 1, refusal, wrote, recorded, driver));
    assert_eq!(
        seen, expected,
        "(act after the reader's NotFound, act runs, result, driver written, recorded, ENI driver): an absent record in the directory that was checked reads as one that records nothing; an entry or a link standing at the name refuses with RecordChanged printing the other owner's directory, listed between the binder's own directory and a quiet owner, and a failed lookup or the directory replaced or moved away refuses, each before any driver write or record"
    );

    owner_dir(&other).unwrap();
    bind_eni(&binder, None, &metadata).unwrap();
    let own = mappings_path(&fixture.state_dir());
    let record = bounded_record(&own).expect("premise: the bind wrote a regular record");
    let before = kernel_logs(&binder);
    let dir = other.clone();
    let ahead = super::replay_control::ahead_of("confirmAbsent", move || {
        fs::write(mappings_path(&dir), "format=4\n").unwrap();
    });
    let released = binder.release(&listed);
    drop(ahead);
    let observed_release = (
        refusal_of(&released),
        bounded_record(&own).as_deref() == Some(record.as_slice()),
        kernel_logs(&binder) == before,
        super::fixture::device_acquired_once_free(&fixture.device_locks(), ENI_BDF).is_ok(),
        super::fixture::acquired_once_free(&fixture.state_dir()).is_ok(),
    );
    fs::remove_file(mappings_path(&other)).unwrap();
    let rerun = binder.release(&listed);
    let rerun = (refusal_of(&rerun), observed(&fixture, ENI_BDF).0);
    assert_eq!(
        observed_release,
        (record_changed(&alias), true, true, true, true),
        "(result, own record kept, kernel logs unchanged, device lock free, owner lock free): a release refuses an entry standing where the reader found no other record with RecordChanged printing the other owner's directory as listed, through a link, before any restore"
    );
    assert_eq!(
        rerun,
        ("Ok".to_owned(), Some("ena".to_owned())),
        "(result, ENI driver): the same release with the same list, once the other owner's record stands still, restores the ENI"
    );
}

fn record_changed(state_dir: &Path) -> String {
    format!("RecordChanged {{ state_dir: {state_dir:?} }}")
}

/// The bind runbook, from the crate's directory.
const RUNBOOK: &str = "../../docs/runbooks/failover/RB-bind-volume.md";

/// The bind runbook's text with each run of whitespace as one space, so a
/// quoted diagnostic matches across the runbook's line breaks.
pub(super) fn runbook_words() -> String {
    let runbook = Path::new(env!("CARGO_MANIFEST_DIR")).join(RUNBOOK);
    let text = fs::read_to_string(&runbook)
        .unwrap_or_else(|error| panic!("{}: {error}", runbook.display()));
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The bind runbook's Deviation and rollback routes each quote the `kestrike-bind` diagnostic for
/// `RecordChanged` once, using `<directory>` for `state_dir`.
#[test]
fn the_bind_runbook_routes_the_record_changed_refusal_as_the_tool_prints_it() {
    let words = runbook_words();
    let refusal = BindError::RecordChanged {
        state_dir: "<directory>".into(),
    };
    let printed = format!("`kestrike-bind: {refusal}`");
    let routes = [
        format!("{printed}: a lookup of the mappings record of the other owner whose"),
        format!("A release that prints {printed} refused before any restore"),
    ];
    assert_eq!(
        routes
            .each_ref()
            .map(|route| words.matches(route.as_str()).count()),
        [1, 1],
        "(the Deviation's route, the rollback's route) each quote {printed} once in {RUNBOOK}"
    );
}

/// The bind runbook's Deviation quotes the `kestrike-bind` diagnostic for `AlreadyBound` whole once,
/// using `<directory>` for `state_dir` and `<volume>` for `requested_volume`, and quotes its start, up to
/// the directory, once more where it speaks of a client that holds the lock.
#[test]
fn the_bind_runbook_routes_the_already_bound_refusal_as_the_tool_prints_it() {
    let words = runbook_words();
    let refusal = BindError::AlreadyBound {
        state_dir: "<directory>".into(),
        requested_volume: Some("<volume>".to_owned()),
    };
    let printed = format!("`kestrike-bind: {refusal}`");
    let start = printed
        .split_once(" \"<directory>\"")
        .map(|(start, _)| start)
        .expect("the diagnostic names the directory");
    let routes = [
        format!("{printed}: the state directory holds a mappings record"),
        format!("refuses with a line that starts {start}`"),
    ];
    assert_eq!(
        routes
            .each_ref()
            .map(|route| words.matches(route.as_str()).count()),
        [1, 1],
        "(the compare's route, the client's route) each quote {printed} or its start once in {RUNBOOK}"
    );
}

fn refusal_of<T: std::fmt::Debug>(result: &Result<T, BindError>) -> String {
    match result {
        Ok(_) => "Ok".to_owned(),
        Err(error @ BindError::RecordChanged { .. }) => error.to_string(),
        Err(BindError::Mappings(MappingsError::Io(error)))
            if error.kind() == io::ErrorKind::NotFound =>
        {
            "Io(NotFound)".to_owned()
        }
        Err(BindError::Mappings(MappingsError::Io(error))) if error.raw_os_error().is_some() => {
            format!("Io(errno {})", error.raw_os_error().unwrap_or_default())
        }
        Err(BindError::Mappings(MappingsError::Format(name))) => format!("Format({name})"),
        Err(other) => format!("unexpected: {other:?}"),
    }
}

/// The binder returns `RecordChanged` naming another owner's directory when
/// that owner's record entry exists at the first lookup but disappears
/// before the read.
#[test]
fn an_entry_that_stood_ahead_of_a_not_found_read_refuses_the_bind() {
    let (mut seen, mut wanted) = (Vec::new(), Vec::new());
    for (entry, premise) in [
        ("a regular file", (true, false, 1, true)),
        ("a dangling link", (true, true, 1, true)),
    ] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let other = fixture.root.join("owner-2");
        owner_dir(&other).unwrap();
        let (alias, quiet) = (
            fixture.root.join("owner-2-alias"),
            fixture.root.join("owner-3"),
        );
        symlink(&other, &alias).unwrap();
        owner_dir(&quiet).unwrap();
        let listed = [fixture.state_dir(), alias.clone(), quiet];
        let record = mappings_path(&other);
        let planted = match entry {
            "a regular file" => fs::write(&record, "format=4\n").is_ok(),
            _ => symlink(fixture.root.join("no-record"), &record).is_ok(),
        };
        let is_link = fs::symlink_metadata(&record).is_ok_and(|meta| meta.is_symlink());
        let runs = std::rc::Rc::new(std::cell::Cell::new(0_usize));
        let (counted, removed) = (std::rc::Rc::clone(&runs), record.clone());
        let ahead = super::replay_control::ahead_of("consultRead", move || {
            counted.set(counted.get() + 1);
            drop(fs::remove_file(&removed));
        });
        let manifest = Fixture::manifest_of(&fixture.host);
        let metadata = FakeMetadata::new();
        let result = binder.bind(&request(false, true, &metadata, &manifest, &listed));
        drop(ahead);
        let refusal = refusal_of(&result);
        let gone = matches!(fs::symlink_metadata(&record), Err(ref error) if error.kind() == io::ErrorKind::NotFound);
        let wrote = !untouched(&binder);
        let recorded = mappings_path(&fixture.state_dir()).exists();
        let driver = observed(&fixture, ENI_BDF).0;
        if recorded {
            drop(binder.release(&[]));
        }
        seen.push((
            entry,
            (planted, is_link, runs.get(), gone),
            (refusal, wrote, recorded, driver),
        ));
        wanted.push((
            entry,
            premise,
            (record_changed(&alias), false, false, Some("ena".to_owned())),
        ));
    }
    assert_eq!(
        seen, wanted,
        "(entry at the first lookup, premise (planted, a link, act runs, gone behind the act), (result, driver written, recorded, ENI driver)): an entry that the first lookup finds without following it, a dangling link included, and whose read answers NotFound refuses with RecordChanged printing the other owner's directory as listed, through a link, between the binder's own directory and a quiet owner, ahead of any second lookup"
    );
}

#[test]
fn a_record_published_between_the_first_lookup_and_the_read_refuses_with_other_owner() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let metadata = FakeMetadata::new();
    let other = fixture.root.join("owner-2");
    owner_dir(&other).unwrap();
    let record = mappings_path(&other);
    let staged = fixture.root.join("staged-record");
    let bound = bind_eni(&binder, None, &metadata).is_ok();
    let copied = fs::copy(mappings_path(&fixture.state_dir()), &staged).is_ok();
    let released = binder.release(&[]).is_ok();
    let names_the_eni = bounded_record(&staged)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .is_some_and(|text| {
            text.lines()
                .any(|line| line == format!("eni.bdf={ENI_BDF}"))
        });
    let absent_ahead = matches!(fs::symlink_metadata(&record), Err(ref error) if error.kind() == io::ErrorKind::NotFound);
    let writes = binder.kernel.writes.borrow().len();
    let acted = std::rc::Rc::new(std::cell::Cell::new((0_usize, false)));
    let (seen, from, to) = (std::rc::Rc::clone(&acted), staged.clone(), record.clone());
    let ahead = super::replay_control::ahead_of("consultRead", move || {
        let (runs, _) = seen.get();
        seen.set((runs + 1, fs::rename(&from, &to).is_ok()));
    });
    let manifest = Fixture::manifest_of(&fixture.host);
    let result = binder.bind(&BindRequest {
        device: None,
        eni: Some(EniRequest {
            id: ENI,
            peers: &PEERS,
            metadata: &metadata,
        }),
        posture: ALLOWLISTED,
        wc: &manifest,
        others: std::slice::from_ref(&other),
    });
    drop(ahead);
    let refused = matches!(
        &result,
        Err(BindError::OtherOwner { bdf, state_dir, .. }) if bdf == ENI_BDF && *state_dir == other
    );
    let result = format!("{result:?}");
    let wrote = binder.kernel.writes.borrow().len() != writes;
    let recorded = mappings_path(&fixture.state_dir()).exists();
    let driver = observed(&fixture, ENI_BDF).0;
    let stands = fs::symlink_metadata(&record).is_ok_and(|meta| meta.is_file());
    if recorded {
        drop(binder.release(&[]));
    }
    assert_eq!(
        (
            bound,
            copied,
            released,
            names_the_eni,
            absent_ahead,
            acted.get()
        ),
        (true, true, true, true, true, (1, true)),
        "premise: a record that names the ENI is staged from a bind released again, the other owner's record name is absent at the first lookup, and the act ran once and renamed the staged record to that name ahead of the read"
    );
    assert_eq!(
        (refused, wrote, recorded, driver.as_deref(), stands),
        (true, false, false, Some("ena"), true),
        "(OtherOwner naming the ENI and the other owner's directory, driver written, recorded, ENI driver, the published record stands): a record published behind an absent first lookup is read and compared: {result}"
    );
}

#[test]
fn a_directory_replaced_between_the_first_lookup_and_a_read_that_succeeds_refuses_the_bind() {
    let mut seen = Vec::new();
    for row in ["the directory moved aside", "the link retargeted"] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let metadata = FakeMetadata::new();
        let owner = fixture.root.join("owner-2");
        let replacement = fixture.root.join("owner-2-replacement");
        owner_dir(&owner).unwrap();
        owner_dir(&replacement).unwrap();
        let named = fixture.root.join("owner-2-link");
        let other = if row == "the link retargeted" {
            symlink(&owner, &named).unwrap();
            named.clone()
        } else {
            owner.clone()
        };
        let bound = bind_eni(&binder, None, &metadata).is_ok();
        let copied = fs::copy(mappings_path(&fixture.state_dir()), mappings_path(&owner)).is_ok();
        let released = binder.release(&[]).is_ok();
        let names_the_eni = bounded_record(&mappings_path(&owner))
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .is_some_and(|text| {
                text.lines()
                    .any(|line| line == format!("eni.bdf={ENI_BDF}"))
            });
        let record = mappings_path(&replacement);
        let refused_alone = fs::write(&record, "format=4\n").is_ok()
            && matches!(
                Mappings::read(&record),
                Err(MappingsError::Format(field)) if field != "state directory"
            );
        let writes = binder.kernel.writes.borrow().len();
        let acted = std::rc::Rc::new(std::cell::Cell::new((0_usize, false)));
        let (ran, link, aside) = (
            std::rc::Rc::clone(&acted),
            named.clone(),
            fixture.root.join("owner-2-aside"),
        );
        let (from, with) = (owner.clone(), replacement.clone());
        let ahead = super::replay_control::ahead_of("consultRead", move || {
            let (runs, _) = ran.get();
            let swapped = if row == "the link retargeted" {
                fs::remove_file(&link).is_ok() && symlink(&with, &link).is_ok()
            } else {
                fs::rename(&from, &aside).is_ok() && fs::rename(&with, &from).is_ok()
            };
            ran.set((runs + 1, swapped));
        });
        let manifest = Fixture::manifest_of(&fixture.host);
        let result = binder.bind(&request(
            false,
            true,
            &metadata,
            &manifest,
            std::slice::from_ref(&other),
        ));
        drop(ahead);
        let wrote = binder.kernel.writes.borrow().len() != writes;
        let recorded = mappings_path(&fixture.state_dir()).exists();
        let driver = observed(&fixture, ENI_BDF).0;
        if recorded {
            drop(binder.release(&[]));
        }
        seen.push((
            row,
            (bound, copied, released, names_the_eni, refused_alone),
            acted.get(),
            (refusal_of(&result), wrote, recorded, driver),
        ));
    }
    let refused = || {
        (
            "Format(state directory)".to_owned(),
            false,
            false,
            Some("ena".to_owned()),
        )
    };
    let premise = (true, true, true, true, true);
    assert_eq!(
        seen,
        [
            ("the directory moved aside", premise, (1, true), refused()),
            ("the link retargeted", premise, (1, true), refused()),
        ],
        "(row, premise (a bind staged the ENI's record, copied into the other owner's directory, released, the copy names the ENI, the reader refuses the replacement's record with another name than the state directory's), (act runs, swapped), (result, driver written, recorded, ENI driver)): a directory replaced behind the first lookup refuses the bind, and the replacement's record is not read in the other owner's place"
    );
}

/// The consult skips the directory the owner lock holds and no other. A listed peer's record names the ENI. At the
/// consult's step the binder's own state path is re-pointed: the locked directory moves aside and a link to the
/// peer's directory takes the path. The list names the locked directory at its new place and the peer. A release
/// of the ENI's record and a bind of the ENI both refuse with `OtherOwner` naming the peer, ahead of any driver
/// write, and the peer's record keeps its bytes: the moved-aside locked directory is skipped by its identity, and
/// the peer is not read as the binder's own directory.
#[test]
fn an_own_state_path_re_pointed_at_a_listed_peer_ahead_of_the_consult_refuses_with_other_owner() {
    let mut seen = Vec::new();
    for (row, step) in [("release", "releaseConsult"), ("bind", "consultRecords")] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let metadata = FakeMetadata::new();
        let own = fixture.state_dir();
        let aside = fixture.root.join("run-aside");
        let peer = fixture.root.join("owner-2");
        owner_dir(&peer).unwrap();
        let bound = bind_eni(&binder, None, &metadata).is_ok();
        let copied = fs::copy(mappings_path(&own), mappings_path(&peer)).is_ok();
        let released = row == "release" || binder.release(&[]).is_ok();
        let record = bounded_record(&mappings_path(&peer));
        let names_the_eni = record
            .clone()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .is_some_and(|text| {
                text.lines()
                    .any(|line| line == format!("eni.bdf={ENI_BDF}"))
            });
        let writes = binder.kernel.writes.borrow().len();
        let acted = std::rc::Rc::new(std::cell::Cell::new((0_usize, false)));
        let (ran, path, moved, target) = (
            std::rc::Rc::clone(&acted),
            own.clone(),
            aside.clone(),
            peer.clone(),
        );
        let ahead = super::replay_control::ahead_of(step, move || {
            let (runs, _) = ran.get();
            let re_pointed = fs::rename(&path, &moved).is_ok() && symlink(&target, &path).is_ok();
            ran.set((runs + 1, re_pointed));
        });
        let others = [aside.clone(), peer.clone()];
        let manifest = Fixture::manifest_of(&fixture.host);
        let result = if row == "release" {
            binder.release(&others)
        } else {
            binder
                .bind(&request(false, true, &metadata, &manifest, &others))
                .map(drop)
        };
        drop(ahead);
        let refused = matches!(
            &result,
            Err(BindError::OtherOwner { bdf, state_dir, .. }) if bdf == ENI_BDF && *state_dir == peer
        );
        let wrote = binder.kernel.writes.borrow().len() != writes;
        let kept = bounded_record(&mappings_path(&peer)) == record;
        let own_record = mappings_path(&aside).exists();
        let driver = observed(&fixture, ENI_BDF).0;
        let restored = fs::remove_file(&own).is_ok() && fs::rename(&aside, &own).is_ok();
        if mappings_path(&own).exists() {
            drop(binder.release(&[]));
        }
        seen.push((
            row,
            (bound, copied, released, names_the_eni, restored),
            acted.get(),
            (refused, wrote, kept, own_record, driver),
            format!("{result:?}"),
        ));
    }
    let premise = (true, true, true, true, true);
    let shown: Vec<_> = seen
        .iter()
        .map(|(row, premise, acted, answer, _)| (*row, *premise, *acted, answer.clone()))
        .collect();
    assert_eq!(
        shown,
        [
            (
                "release",
                premise,
                (1, true),
                (true, false, true, true, Some("vfio-pci".to_owned()))
            ),
            (
                "bind",
                premise,
                (1, true),
                (true, false, true, false, Some("ena".to_owned()))
            ),
        ],
        "(row, premise (a bind wrote the ENI's record, copied into the peer's directory, the bind row released it, the copy names the ENI, the path restored), (act runs, re-pointed), (OtherOwner naming the ENI and the peer, driver written, the peer's record keeps its bytes, a record in the locked directory, ENI driver)): {seen:?}"
    );
}

#[test]
fn an_own_state_path_re_pointed_at_a_listed_peer_leaves_the_bind_s_and_the_release_s_record_acts_in_the_locked_directory()
 {
    let mut seen = Vec::new();
    for (row, step, fail) in [
        ("bind", "bindPreflight", None),
        ("bind", "publish", None),
        ("bind", "unlink", Some("vfio-pci/bind")),
        ("release", "readRecord", None),
        ("release", "unlink", None),
    ] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let metadata = FakeMetadata::new();
        let own = fixture.state_dir();
        let aside = fixture.root.join("run-aside");
        let peer = fixture.root.join("owner-2");
        owner_dir(&peer).unwrap();
        let recorded = bind_volume(&binder, VOLUME, ALLOWLISTED).is_ok();
        let copied = fs::copy(mappings_path(&own), mappings_path(&peer)).is_ok();
        let released = binder.release(&[]).is_ok();
        let bound = row == "bind" || bind_eni(&binder, None, &metadata).is_ok();
        let record = bounded_record(&mappings_path(&peer));
        let names_the_controller = record
            .clone()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .is_some_and(|text| {
                let named = |bdf: &str| text.lines().any(|line| line == bdf);
                named(&format!("nvme.bdf={BDF}")) && !named(&format!("eni.bdf={ENI_BDF}"))
            });
        let acted = std::rc::Rc::new(std::cell::Cell::new((0_usize, false)));
        let (ran, path, moved, target) = (
            std::rc::Rc::clone(&acted),
            own.clone(),
            aside.clone(),
            peer.clone(),
        );
        let ahead = super::replay_control::ahead_of(step, move || {
            let (runs, _) = ran.get();
            let re_pointed = fs::rename(&path, &moved).is_ok() && symlink(&target, &path).is_ok();
            ran.set((runs + 1, re_pointed));
        });
        let others = [peer.clone()];
        let manifest = Fixture::manifest_of(&fixture.host);
        binder.kernel.fail.replace(fail);
        let result = if row == "release" {
            binder.release(&others)
        } else {
            binder
                .bind(&request(false, true, &metadata, &manifest, &others))
                .map(drop)
        };
        binder.kernel.fail.replace(None);
        drop(ahead);
        let answer = match &result {
            Ok(()) => "Ok",
            Err(BindError::Step { .. }) => "Step",
            Err(_) => "another refusal",
        };
        let kept = bounded_record(&mappings_path(&peer)) == record;
        let own_record = bounded_record(&mappings_path(&aside))
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .map(|text| {
                text.lines()
                    .any(|line| line == format!("eni.bdf={ENI_BDF}"))
            });
        let driver = observed(&fixture, ENI_BDF).0;
        let restored = fs::remove_file(&own).is_ok() && fs::rename(&aside, &own).is_ok();
        if mappings_path(&own).exists() {
            drop(binder.release(&[]));
        }
        seen.push((
            (row, step),
            (
                recorded,
                copied,
                released,
                bound,
                names_the_controller,
                restored,
            ),
            acted.get(),
            (answer, kept, own_record, driver),
            format!("{result:?}"),
        ));
    }
    let premise = (true, true, true, true, true, true);
    let shown: Vec<_> = seen
        .iter()
        .map(|(row, premise, acted, answer, _)| (*row, *premise, *acted, answer.clone()))
        .collect();
    let (vfio, ena) = (Some("vfio-pci".to_owned()), Some("ena".to_owned()));
    assert_eq!(
        shown,
        [
            (
                ("bind", "bindPreflight"),
                premise,
                (1, true),
                ("Ok", true, Some(true), vfio.clone())
            ),
            (
                ("bind", "publish"),
                premise,
                (1, true),
                ("Ok", true, Some(true), vfio)
            ),
            (
                ("bind", "unlink"),
                premise,
                (1, true),
                ("Step", true, None, ena.clone())
            ),
            (
                ("release", "readRecord"),
                premise,
                (1, true),
                ("Ok", true, None, ena.clone())
            ),
            (
                ("release", "unlink"),
                premise,
                (1, true),
                ("Ok", true, None, ena)
            ),
        ],
        "((row, step), premise (a bind wrote the controller's record, copied into the peer's directory, a release removed it, the release rows bound the ENI, the copy names the controller and not the ENI, the path restored), (act runs, re-pointed), (answer, the peer's record keeps its bytes, the locked directory's record names the ENI, ENI driver)): {seen:?}"
    );
}

#[test]
fn a_bind_refuses_a_link_at_its_own_record_s_name_and_a_lookup_of_it_that_fails() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let root = unsafe { libc::geteuid() } == 0;
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for row in [
        "a dangling link",
        "a link to another record",
        "a directory without search permission",
    ] {
        if root && row == "a directory without search permission" {
            use std::io::Write;
            let _written = writeln!(
                io::stderr(),
                "not run: root looks an entry up in a directory of mode 0o600"
            );
            continue;
        }
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let metadata = FakeMetadata::new();
        let own = fixture.state_dir();
        let record = mappings_path(&own);
        let other = fixture.root.join("owner-2");
        owner_dir(&other).unwrap();
        fs::write(mappings_path(&other), b"another record").unwrap();
        let planted = match row {
            "a dangling link" => symlink(fixture.root.join("no-record"), &record).is_ok(),
            "a link to another record" => symlink(mappings_path(&other), &record).is_ok(),
            _ => true,
        };
        let closed = std::rc::Rc::new(std::cell::Cell::new(false));
        let (ran, dir) = (std::rc::Rc::clone(&closed), own.clone());
        let ahead = (row == "a directory without search permission").then(|| {
            super::replay_control::ahead_of("bindPreflight", move || {
                ran.set(fs::set_permissions(&dir, fs::Permissions::from_mode(0o600)).is_ok());
            })
        });
        let result = bind_eni(&binder, None, &metadata);
        drop(ahead);
        let reopened =
            !closed.get() || fs::set_permissions(&own, fs::Permissions::from_mode(0o700)).is_ok();
        let refusal = match &result {
            Err(BindError::Mappings(MappingsError::Io(error))) => Some(error.raw_os_error()),
            _ => None,
        };
        let linked = fs::symlink_metadata(&record).is_ok_and(|meta| meta.is_symlink());
        let errno = match row {
            "a directory without search permission" => libc::EACCES,
            _ => libc::ELOOP,
        };
        seen.push((
            row,
            (planted, reopened),
            refusal,
            linked,
            untouched(&binder),
            format!("{result:?}"),
        ));
        expected.push((
            row,
            (true, true),
            Some(Some(errno)),
            row != "a directory without search permission",
            true,
        ));
    }
    let shown: Vec<_> = seen
        .iter()
        .map(|(row, premise, refusal, linked, untouched, _)| {
            (*row, *premise, *refusal, *linked, *untouched)
        })
        .collect();
    assert_eq!(
        shown, expected,
        "(row, (planted, the directory reopened), the mappings refusal's errno, a link at the record's name, no driver write): {seen:?}"
    );
}

#[test]
fn a_second_bind_is_refused_at_the_owner_lock_while_a_bind_s_staging_file_stands() {
    use std::os::unix::fs::MetadataExt;
    let fixture = Fixture::new(4096);
    let (first, second) = (new_binder(&fixture), new_binder(&fixture));
    let state = fixture.state_dir();
    let staging = state.join("mappings.tmp");
    let seen = std::rc::Rc::new(std::cell::RefCell::new(None));
    let (log, at, dir) = (std::rc::Rc::clone(&seen), staging.clone(), state.clone());
    let observe = Box::new(move |step| {
        if step != RecordStep::Rename || log.borrow().is_some() {
            return;
        }
        let inode = |path: &Path| fs::symlink_metadata(path).ok().map(|meta| meta.ino());
        let standing = inode(&at);
        let metadata = FakeMetadata::new();
        let manifest = Fixture::manifest_of(&second.host);
        let refused = match second.bind(&request(false, true, &metadata, &manifest, &[])) {
            Err(BindError::Lock(error)) => Some(error.kind()),
            _ => None,
        };
        let direct = OwnerLock::acquire(&dir).err().map(|error| error.kind());
        *log.borrow_mut() = Some((standing.is_some(), refused, direct, inode(&at) == standing));
    });
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe,
    }));
    let bound = bind_eni(&first, None, &FakeMetadata::new()).is_ok();
    SCRIPT.take();
    let would_block = Some(io::ErrorKind::WouldBlock);
    assert_eq!(
        (bound, *seen.borrow()),
        (true, Some((true, would_block, would_block, true))),
        "(the first bind, at its rename (a staging file stands, the second bind's lock refusal, a direct acquire, the staging file's inode unchanged))"
    );
    assert!(!staging.exists());
}

#[test]
fn a_release_refuses_a_record_whose_original_driver_no_bind_writes_and_keeps_the_record() {
    let mut seen = Vec::new();
    for (row, field, volume) in [
        ("the controller", "nvme.original_driver", true),
        ("the ENI", "eni.original_driver", false),
    ] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let metadata = FakeMetadata::new();
        let manifest = Fixture::manifest_of(&fixture.host);
        let bound = binder
            .bind(&request(volume, !volume, &metadata, &manifest, &[]))
            .is_ok();
        let path = mappings_path(&fixture.state_dir());
        let text = fs::read_to_string(&path).unwrap();
        let line = text
            .lines()
            .find(|line| line.starts_with(field))
            .unwrap()
            .to_owned();
        let forged = text.replace(&line, &format!("{field}=vfio-pci"));
        fs::write(&path, &forged).unwrap();
        let writes = binder.kernel.writes.borrow().len();
        let released = binder.release(&[]);
        let refused = matches!(
            &released,
            Err(BindError::Mappings(MappingsError::Format(
                "original_driver"
            )))
        );
        let kept = fs::read_to_string(&path).ok().as_ref() == Some(&forged);
        let wrote = binder.kernel.writes.borrow().len() != writes;
        fs::write(&path, &text).unwrap();
        let restored = binder.release(&[]).is_ok();
        seen.push((
            row,
            (bound, restored),
            (refused, kept, wrote),
            format!("{released:?}"),
        ));
    }
    let shown: Vec<_> = seen
        .iter()
        .map(|(row, premise, answer, _)| (*row, *premise, *answer))
        .collect();
    assert_eq!(
        shown,
        [
            ("the controller", (true, true), (true, true, false)),
            ("the ENI", (true, true), (true, true, false)),
        ],
        "(row, (bound, the true record releases), (the refusal, the record kept, a driver write)): {seen:?}"
    );
}

/// Behind the owner lock and its sweep, a release reads its record through the lock's read ahead of the checks
/// of the record, the host and the devices and of every restore, so a record that the read refuses is
/// returned with the field's name: no driver file is written, no
/// `ip` command runs, the ENI stays on `vfio-pci` and the record keeps its bytes. Each row replaces one text of
/// the record a bind of the ENI wrote: a next hop's MAC by the same MAC with its group bit set; the ENI's
/// address by `198.51.100.5`, outside the record's `10.0.1.0/24`, and by `10.0.1.6`, inside it and beside the
/// record's one saved address; and the ENI's MAC by all zeros, by the group
/// MAC `01:00:5e:90:10:01` and by broadcast. With the bind's own text back in place the release goes through,
/// so each row's fixture is one a release restores.
#[test]
fn a_release_over_a_record_the_read_refuses_returns_the_field_s_name_and_changes_no_driver() {
    let mac = "eni.mac=0a:11:22:33:44:55\n";
    let rows = [
        (
            "a next hop under a group MAC",
            "@0a:00:00:00:01:09",
            "@0b:00:00:00:01:09",
            "eni.next_hops",
        ),
        (
            "an address outside the subnet",
            "eni.ipv4=10.0.1.5\n",
            "eni.ipv4=198.51.100.5\n",
            "eni.ipv4",
        ),
        (
            "an address the saved addresses lack",
            "eni.ipv4=10.0.1.5\n",
            "eni.ipv4=10.0.1.6\n",
            "eni.ipv4",
        ),
        (
            "the all-zero MAC",
            mac,
            "eni.mac=00:00:00:00:00:00\n",
            "eni.mac",
        ),
        ("a group MAC", mac, "eni.mac=01:00:5e:90:10:01\n", "eni.mac"),
        (
            "the broadcast MAC",
            mac,
            "eni.mac=ff:ff:ff:ff:ff:ff\n",
            "eni.mac",
        ),
    ];
    let mut wrong = Vec::new();
    for (row, from, to, field) in rows {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        bind_eni(&binder, None, &FakeMetadata::new()).unwrap();
        let path = mappings_path(&fixture.state_dir());
        let text = fs::read_to_string(&path).unwrap();
        let edited = replaced_once(&text, from, to);
        fs::write(&path, &edited).unwrap();
        let [writes, runs, ..] = kernel_logs(&binder);
        let released = binder.release(&[]);
        let refused = matches!(
            &released,
            Err(BindError::Mappings(MappingsError::Format(named))) if *named == field
        );
        let [written, ran, ..] = kernel_logs(&binder);
        let on_vfio = observed(&fixture, ENI_BDF).0.as_deref() == Some("vfio-pci");
        let kept = fs::read_to_string(&path).ok().as_ref() == Some(&edited);
        fs::write(&path, &text).unwrap();
        let restored = binder.release(&[]).is_ok();
        let answer = (refused, written != writes, ran != runs, on_vfio, kept);
        if answer != (true, false, false, true, true) || !restored {
            wrong.push((row, answer, restored, format!("{released:?}")));
        }
    }
    assert!(
        wrong.is_empty(),
        "(row, (the refusal names the field, a driver write, an `ip` run, the ENI on vfio-pci, the record kept), the bind's own record releases): {wrong:?}"
    );
}

/// One text of a client's ENI record of the record fixtures, replaced so that the read refuses the record: (the
/// row, the text, its replacement, the field the read names). The rows are a next hop's MAC with its group bit
/// set, the ENI's address at `198.51.100.5`, outside the record's `10.0.1.0/24`, the ENI's address at
/// `10.0.1.6`, inside that subnet and beside the one saved address `10.0.1.5`, and the ENI's MAC as the
/// group MAC `01:00:5e:90:10:01`.
const REFUSED_TEXTS: [(&str, &str, &str, &str); 4] = [
    (
        "a next hop under a group MAC",
        "@0a:00:00:00:01:00",
        "@0b:00:00:00:01:00",
        "eni.next_hops",
    ),
    (
        "an address outside the subnet",
        "eni.ipv4=10.0.1.5\n",
        "eni.ipv4=198.51.100.5\n",
        "eni.ipv4",
    ),
    (
        "an address the saved addresses lack",
        "eni.ipv4=10.0.1.5\n",
        "eni.ipv4=10.0.1.6\n",
        "eni.ipv4",
    ),
    (
        "a group MAC",
        "eni.mac=0a:11:22:33:44:55\n",
        "eni.mac=01:00:5e:90:10:01\n",
        "eni.mac",
    ),
];

/// Another owner's state directory under the fixture's root with a client's record in it, of an ENI at another
/// PCI address than the fixture's ENI: the directory, the record's path and the record's text as the writer
/// wrote it.
fn other_owner_s_record(fixture: &Fixture) -> (std::path::PathBuf, std::path::PathBuf, String) {
    let other = fixture.root.join("owner-2");
    owner_dir(&other).unwrap();
    let mut client = super::mappings_tests::sample(None);
    client.nvme = None;
    let mut elsewhere = super::mappings_tests::eni(1);
    elsewhere.eni.bdf = SECONDARY_BDF.into();
    client.eni = Some(elsewhere);
    let record = mappings_path(&other);
    client.write(&record).unwrap();
    let written = fs::read_to_string(&record).unwrap();
    (other, record, written)
}

/// A bind's consult reads each other owner's record through the same read, so a record of another owner that
/// the read refuses ends the bind with the field's name, ahead of its next hops' resolution, of its own
/// record's publication and of every driver write, and leaves that record as it stood. The other owner's
/// record is a client's, of an ENI at another PCI address than the one this bind takes, so the read's refusal
/// is the consult's one ground: beside that record as the writer wrote it, the same bind goes through. The
/// fixture's gateway entry stands stale and the binder holds an answer for it, so a bind that resolved its next
/// hops ahead of its consult would flush and solicit the gateway: the refused bind shows neither, and the bind
/// that goes through shows both.
#[test]
fn a_bind_s_consult_of_another_owner_s_record_the_read_refuses_returns_the_field_s_name() {
    let mut wrong = Vec::new();
    for (row, from, to, field) in REFUSED_TEXTS {
        let fixture = Fixture::new(4096);
        let metadata = FakeMetadata::new();
        let (other, record, written) = other_owner_s_record(&fixture);
        let edited = replaced_once(&written, from, to);
        fs::write(&record, &edited).unwrap();
        stale_gateway(&fixture);
        let binder = new_binder(&fixture);
        let gateway = Ipv4Addr::new(10, 0, 1, 1);
        (binder.kernel.answers.borrow_mut()).insert(gateway, "0a:00:00:00:01:01");
        let manifest = Fixture::manifest_of(&fixture.host);
        let others = [other];
        let consulted = binder.bind(&request(false, true, &metadata, &manifest, &others));
        let refused = matches!(
            &consulted,
            Err(BindError::Mappings(MappingsError::Format(named))) if *named == field
        );
        let clean = without_effects(&binder);
        let kept = fs::read_to_string(&record).ok().as_ref() == Some(&edited);
        fs::write(&record, &written).unwrap();
        let admitted = binder
            .bind(&request(false, true, &metadata, &manifest, &others))
            .is_ok();
        let flushed = (binder.kernel.runs.borrow().iter()).any(|run| run.contains("neigh flush"));
        let solicited = !binder.kernel.solicits.borrow().is_empty();
        let answer = ((refused, clean, kept), (admitted, flushed, solicited));
        if answer != ((true, true, true), (true, true, true)) {
            wrong.push((row, answer, format!("{consulted:?}")));
        }
    }
    assert!(
        wrong.is_empty(),
        "(row, ((the refusal names the field, no driver write, neighbor change or record, the other owner's record kept), (the bind beside the record as written, its flush of the gateway, its solicitation))): {wrong:?}"
    );
}

/// A release's check of the other owners' records reads each through the same read. Beside another owner's
/// record that the read refuses, a release of a record that reads returns the field's name, writes no driver
/// file, runs no `ip` command, leaves the ENI on `vfio-pci` and keeps both records; beside that record as the
/// writer wrote it, the same release goes through. The other owner's record names another PCI address than the
/// released ENI's, so the read's refusal is the check's one ground.
#[test]
fn a_release_beside_another_owner_s_record_the_read_refuses_returns_the_field_s_name_and_keeps_both()
 {
    let mut wrong = Vec::new();
    for (row, from, to, field) in REFUSED_TEXTS {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        bind_eni(&binder, None, &FakeMetadata::new()).unwrap();
        let own = mappings_path(&fixture.state_dir());
        let bound = fs::read_to_string(&own).unwrap();
        let (other, record, written) = other_owner_s_record(&fixture);
        let edited = replaced_once(&written, from, to);
        fs::write(&record, &edited).unwrap();
        let others = [other];
        let [writes, runs, ..] = kernel_logs(&binder);
        let released = binder.release(&others);
        let refused = matches!(
            &released,
            Err(BindError::Mappings(MappingsError::Format(named))) if *named == field
        );
        let [written_to, ran, ..] = kernel_logs(&binder);
        let on_vfio = observed(&fixture, ENI_BDF).0.as_deref() == Some("vfio-pci");
        let kept = fs::read_to_string(&own).ok().as_ref() == Some(&bound)
            && fs::read_to_string(&record).ok().as_ref() == Some(&edited);
        fs::write(&record, &written).unwrap();
        let restored = binder.release(&others).is_ok();
        let answer = (refused, written_to != writes, ran != runs, on_vfio, kept);
        if answer != (true, false, false, true, true) || !restored {
            wrong.push((row, answer, restored, format!("{released:?}")));
        }
    }
    assert!(
        wrong.is_empty(),
        "(row, (the refusal names the field, a driver write, an `ip` run, the ENI on vfio-pci, both records kept), the release beside the record as written): {wrong:?}"
    );
}

/// A bind publishes its record ahead of every driver write, and the record's encoder reads it back through the
/// read. So a bind over a MAC that names no single station writes no driver file and leaves no record. In this
/// fixture the metadata's listing and the one device agree on the MAC and the next hops stand reachable, so
/// such a bind passes its discovery and its next hops and ends at the step `mappings` with the encoder's
/// `InvalidInput`, and each `ip` command it ran is a `show`. A host where a second device carries the MAC, or
/// where a hop does not resolve, refuses the bind earlier, at its discovery or at its next hops.
/// The rows are the all-zero MAC, the group MAC `01:00:5e:90:10:01` and broadcast. Where the two agree on
/// `00:00:5e:00:53:01` the bind goes through, and the record it published reads back as the one it returned,
/// under that MAC, so the fixture's change of MAC is no ground of the refusals. A binder that moved a device
/// ahead of its record would have written a driver file by the time the record is refused.
#[test]
fn a_bind_of_an_eni_whose_mac_names_no_single_station_ends_at_the_record_s_publication() {
    let rows = [
        ("00:00:00:00:00:00", None),
        ("01:00:5e:90:10:01", None),
        ("ff:ff:ff:ff:ff:ff", None),
        (
            "00:00:5e:00:53:01",
            Some([0x00, 0x00, 0x5e, 0x00, 0x53, 0x01]),
        ),
    ];
    let mut wrong = Vec::new();
    for (mac, admitted) in rows {
        let fixture = Fixture::new(4096);
        fixture.file("sys/class/net/ens6/address", &format!("{mac}\n"));
        let metadata = FakeMetadata::new();
        {
            let mut paths = metadata.0.lock().unwrap();
            let agreed: Vec<_> = paths
                .drain()
                .map(|(path, body)| (path.replace(ENI_MAC, mac), body.replace(ENI_MAC, mac)))
                .collect();
            paths.extend(agreed);
        }
        let binder = new_binder(&fixture);
        let bound = bind_eni(&binder, None, &metadata);
        let path = mappings_path(&fixture.state_dir());
        let recorded = path.exists();
        let held = match (&bound, admitted) {
            (Ok(mappings), Some(admitted)) => {
                Mappings::read(&path).ok().as_ref() == Some(mappings)
                    && mappings.eni.as_ref().map(|binding| binding.eni.mac) == Some(admitted)
            }
            (
                Err(BindError::Step {
                    step: "mappings",
                    error: Some(error),
                    ..
                }),
                None,
            ) => {
                let shows = (binder.kernel.runs.borrow().iter())
                    .all(|run| run == fake_links::VERSION || run.contains(" show"));
                error.kind() == io::ErrorKind::InvalidInput
                    && untouched(&binder)
                    && shows
                    && !recorded
            }
            _ => false,
        };
        if !held {
            let (writes, runs) = (binder.kernel.writes.borrow(), binder.kernel.runs.borrow());
            let answer = bound.map(|mappings| mappings.eni.map(|binding| binding.eni.mac));
            let published = fs::read_to_string(&path).ok();
            wrong.push(format!(
                "{mac}: {answer:02x?}; the record: {published:?}; driver writes: {writes:?}; runs: {runs:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// If the first lookup of another owner's record returns an error other than
/// `NotFound` and the reader then answers `NotFound`, the bind refuses with
/// the lookup's error.
#[test]
fn a_first_lookup_that_fails_otherwise_refuses_where_the_reader_finds_no_record() {
    use std::os::unix::fs::PermissionsExt;
    // Root searches a directory of mode 0o000, so the case needs another user.
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    if unsafe { libc::geteuid() } == 0 {
        use std::io::Write;
        let _written = writeln!(
            io::stderr(),
            "not run: root searches a directory of mode 0o000, so no first lookup fails"
        );
        return;
    }
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let other = fixture.root.join("owner-2");
    owner_dir(&other).unwrap();
    let record = mappings_path(&other);
    let closed = fs::set_permissions(&other, fs::Permissions::from_mode(0o000)).is_ok();
    let first = fs::symlink_metadata(&record)
        .map(drop)
        .map_err(|error| error.kind());
    let runs = std::rc::Rc::new(std::cell::Cell::new(0_usize));
    let acted = std::rc::Rc::new(std::cell::Cell::new((false, false)));
    let (counted, seen, dir, name) = (
        std::rc::Rc::clone(&runs),
        std::rc::Rc::clone(&acted),
        other.clone(),
        record.clone(),
    );
    let ahead = super::replay_control::ahead_of("consultRead", move || {
        counted.set(counted.get() + 1);
        let reopened = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).is_ok();
        let absent = matches!(fs::symlink_metadata(&name), Err(ref error) if error.kind() == io::ErrorKind::NotFound);
        seen.set((reopened, absent));
    });
    let manifest = Fixture::manifest_of(&fixture.host);
    let metadata = FakeMetadata::new();
    let result = binder.bind(&BindRequest {
        device: None,
        eni: Some(EniRequest {
            id: ENI,
            peers: &PEERS,
            metadata: &metadata,
        }),
        posture: ALLOWLISTED,
        wc: &manifest,
        others: std::slice::from_ref(&other),
    });
    drop(ahead);
    drop(fs::set_permissions(
        &other,
        fs::Permissions::from_mode(0o700),
    ));
    let refused_denied = matches!(
        result,
        Err(BindError::Mappings(MappingsError::Io(ref error)))
            if error.kind() == io::ErrorKind::PermissionDenied
    );
    let result = format!("{result:?}");
    let absent = matches!(fs::symlink_metadata(&record), Err(ref error) if error.kind() == io::ErrorKind::NotFound);
    let wrote = !untouched(&binder);
    let recorded = mappings_path(&fixture.state_dir()).exists();
    let driver = observed(&fixture, ENI_BDF).0;
    if recorded {
        drop(binder.release(&[]));
    }
    assert_eq!(
        (closed, first, runs.get(), acted.get(), absent),
        (
            true,
            Err(io::ErrorKind::PermissionDenied),
            1,
            (true, true),
            true
        ),
        "premise: the first lookup fails with PermissionDenied, the act ran once, reopened the directory and found the name absent ahead of the read, and the directory holds no record"
    );
    assert_eq!(
        (refused_denied, wrote, recorded, driver.as_deref()),
        (true, false, false, Some("ena")),
        "a first lookup that fails with another error than absence refuses with that error where the reader then answers NotFound: {result}"
    );
}

/// If the confirming lookup of another owner's record returns an error other
/// than `NotFound` after the reader answered `NotFound`, the bind refuses
/// with the lookup's error.
#[test]
fn a_confirming_lookup_that_fails_otherwise_refuses_where_the_reader_found_no_record() {
    use std::os::unix::fs::PermissionsExt;
    // Root searches a directory of mode 0o000, so the case needs another user.
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    if unsafe { libc::geteuid() } == 0 {
        use std::io::Write;
        let _written = writeln!(
            io::stderr(),
            "not run: root searches a directory of mode 0o000, so no confirming lookup fails"
        );
        return;
    }
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let other = fixture.root.join("owner-2");
    owner_dir(&other).unwrap();
    let record = mappings_path(&other);
    let runs = std::rc::Rc::new(std::cell::Cell::new(0_usize));
    let acted = std::rc::Rc::new(std::cell::Cell::new((false, Ok(()))));
    let (counted, seen, dir, name) = (
        std::rc::Rc::clone(&runs),
        std::rc::Rc::clone(&acted),
        other.clone(),
        record.clone(),
    );
    let ahead = super::replay_control::ahead_of("confirmAbsent", move || {
        counted.set(counted.get() + 1);
        let closed = fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).is_ok();
        let lookup = fs::symlink_metadata(&name)
            .map(drop)
            .map_err(|error| error.kind());
        seen.set((closed, lookup));
    });
    let manifest = Fixture::manifest_of(&fixture.host);
    let metadata = FakeMetadata::new();
    let listed = [fixture.state_dir(), other.clone()];
    let result = binder.bind(&request(false, true, &metadata, &manifest, &listed));
    drop(ahead);
    let reopened = fs::set_permissions(&other, fs::Permissions::from_mode(0o700)).is_ok();
    let refusal = refusal_of(&result);
    let absent = matches!(fs::symlink_metadata(&record), Err(ref error) if error.kind() == io::ErrorKind::NotFound);
    let wrote = !untouched(&binder);
    let recorded = mappings_path(&fixture.state_dir()).exists();
    let driver = observed(&fixture, ENI_BDF).0;
    if recorded {
        drop(binder.release(&[]));
    }
    assert_eq!(
        (runs.get(), acted.get(), reopened, absent),
        (1, (true, Err(io::ErrorKind::PermissionDenied)), true, true),
        "premise: the act ran once behind the reader's NotFound and closed the directory, a lookup of the record's name then fails with PermissionDenied, and the reopened directory holds no record"
    );
    assert_eq!(
        (refusal, wrote, recorded, driver.as_deref()),
        (
            format!("Io(errno {})", libc::EACCES),
            false,
            false,
            Some("ena")
        ),
        "(result, driver written, recorded, ENI driver): a confirming lookup that fails with another error than absence refuses with that error, before any driver write or record"
    );
}

/// A bind that finds a requested device's lock held by another bind moves
/// nothing and writes no record, and a release refuses with `Lock` while a
/// recorded device's lock is held. A lock held before the bind refuses
/// before the next hops change any neighbor entry; once the controller
/// moved, the bind still holds both devices' locks, so another holder takes
/// neither before the ENI moves.
#[test]
fn a_locked_device_refuses_the_bind_and_a_bind_holds_its_locks_through_the_moves() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    stale_gateway(&fixture);
    let held = fixture.lock_device(ENI_BDF);
    let refused = bind_eni(&binder, Some(VOLUME), &FakeMetadata::new());
    assert!(matches!(refused, Err(BindError::Lock(_))), "{refused:?}");
    assert!(neighbors_untouched(&binder));
    assert!(untouched(&binder));
    assert!(!mappings_path(&fixture.state_dir()).exists());
    drop(held);

    binder
        .kernel
        .answers
        .borrow_mut()
        .insert(Ipv4Addr::new(10, 0, 1, 1), "0a:00:00:00:01:01");
    let locks = fixture.device_locks();
    let taken = std::rc::Rc::new(std::cell::RefCell::new(None));
    let keep = taken.clone();
    binder.kernel.after_write.replace(Some((
        "vfio-pci/bind",
        Box::new(move || {
            *keep.borrow_mut() = Some([BDF, ENI_BDF].map(|bdf| {
                DeviceLock::acquire(&locks, bdf)
                    .map(drop)
                    .map_err(|error| error.kind())
            }));
        }),
    )));
    bind_eni(&binder, Some(VOLUME), &FakeMetadata::new()).unwrap();
    let taken = taken
        .borrow_mut()
        .take()
        .expect("the hook ran after the controller moved");
    assert_eq!(
        taken,
        [Err(std::io::ErrorKind::WouldBlock); 2],
        "the bind holds both devices' locks from its ownership check through its moves"
    );
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("vfio-pci"));
    let held = fixture.lock_device(BDF);
    let writes = binder.kernel.writes.borrow().len();
    assert!(
        matches!(binder.release(&[]), Err(BindError::Lock(_))),
        "release holds every recorded device's lock before it checks or restores one"
    );
    assert_eq!(
        binder.kernel.writes.borrow().len(),
        writes,
        "nothing restored"
    );
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("vfio-pci"));
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("vfio-pci"));
    assert!(
        mappings_path(&fixture.state_dir()).exists(),
        "the record stays"
    );
    drop(held);
    binder.release(&[]).unwrap();
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("nvme"));
}

#[test]
fn a_refused_inotify_instance_refuses_the_check_with_the_kernel_s_error() {
    let id =
        "bind::binder_tests::a_refused_inotify_instance_refuses_the_check_with_the_kernel_s_error";
    crate::exact_child::run(id, std::time::Duration::from_secs(60), || {
        let checked = |fixture: &Fixture| fixture.host.check_unused("nvme1n1").map(drop);
        let unverifiable = Err(IdentityError::Unverifiable("configfs"));
        let mut unpinned = Fixture::new(4096);
        fs::remove_dir_all(unpinned.host.sys.join("kernel")).unwrap();
        let mut fixture = Fixture::new(4096);
        assert_eq!(
            [checked(&fixture), checked(&unpinned)],
            [Ok(()), unverifiable.clone()],
            "premise: over the fixture's stand-in the idle host is admitted, and a configfs \
             reading that cannot be verified refuses with its label"
        );
        fixture.host.unwatched = false;
        unpinned.host.unwatched = false;
        for errno in [libc::EMFILE, libc::ENFILE, libc::ENOMEM] {
            super::tool_tests::refuse(libc::SYS_inotify_init1, errno);
            let refused = IdentityError::InotifyInstance(Some(errno));
            assert_eq!(checked(&fixture), Err(refused.clone()), "errno {errno}");
            assert_eq!(
                checked(&unpinned),
                unverifiable,
                "errno {errno}: an unverifiable configfs reading keeps its own label"
            );
            let binder = new_binder(&fixture);
            let bound = bind_volume(&binder, VOLUME, ALLOWLISTED).map(drop);
            let line = bound.as_ref().map_err(BindError::to_string);
            let kernel = io::Error::from_raw_os_error(errno);
            assert_eq!(
                line,
                Err(format!(
                    "identity: inotify-instance bound=fs.inotify.max_user_instances error={kernel}"
                )),
                "errno {errno}"
            );
            assert!(
                matches!(bound, Err(BindError::Identity(found)) if found == refused),
                "errno {errno}"
            );
            assert!(without_effects(&binder), "errno {errno}: no driver write");
        }
        let stand_in = Fixture::new(4096);
        super::tool_tests::forbid(libc::SYS_inotify_init1);
        assert_eq!(
            checked(&stand_in),
            Ok(()),
            "a fixture's stand-in asks the kernel for no instance"
        );
    });
}

/// Whether the binder's kernel saw no driver write and no neighbor change, and
/// its state directory holds no record.
pub(super) fn without_effects(binder: &Binder<FakeKernel>) -> bool {
    untouched(binder) && neighbors_untouched(binder) && !mappings_path(&binder.state_dir).exists()
}

/// A request for the fixture's controller when `volume` is set and its ENI
/// when `eni` is, under the fixture's approved module and the allowlisted
/// posture, refusing devices `others` records.
pub(super) fn request<'r>(
    volume: bool,
    eni: bool,
    metadata: &'r FakeMetadata,
    wc: &'r super::wc::WcManifest,
    others: &'r [std::path::PathBuf],
) -> BindRequest<'r> {
    BindRequest {
        device: volume.then_some(DeviceRequest::ebs(VOLUME)),
        eni: eni.then_some(EniRequest {
            id: ENI,
            peers: &PEERS,
            metadata,
        }),
        posture: ALLOWLISTED,
        wc,
        others,
    }
}

/// Replaces `bdf`'s IOMMU group member listing with a regular file, so opening
/// it fails with an error other than `NotFound` whatever the caller's
/// privileges.
fn unreadable_group(fixture: &Fixture, bdf: &str) {
    let members = fixture.host.pci(bdf).join("iommu_group/devices");
    fs::remove_dir_all(&members).unwrap();
    fs::write(&members, "").unwrap();
}

/// Only a member listing that is absent represents a missing IOMMU group. In
/// the allowlisted no-IOMMU posture, an unreadable listing of the controller's
/// or the ENI's group refuses with `Group` before any driver write, neighbor
/// change or record, while a missing group still binds; an unreadable listing
/// refuses on an IOMMU host too. The group classifier also refuses a listing
/// whose iteration fails, which the fixture's filesystem cannot produce, so
/// that case calls the classifier directly.
#[test]
fn an_unreadable_iommu_group_listing_refuses_binding() {
    let metadata = FakeMetadata::new();
    for (bdf, volume) in [(BDF, true), (ENI_BDF, false)] {
        for missing in [false, true] {
            let fixture = Fixture::new(4096);
            let binder = new_binder(&fixture);
            if missing {
                fs::remove_file(fixture.host.pci(bdf).join("iommu_group")).unwrap();
            } else {
                stale_gateway(&fixture);
                unreadable_group(&fixture, bdf);
            }
            let manifest = Fixture::manifest_of(&fixture.host);
            let outcome = binder.bind(&request(volume, !volume, &metadata, &manifest, &[]));
            if missing {
                assert!(
                    outcome.is_ok(),
                    "{bdf}: a missing group binds without an IOMMU: {outcome:?}"
                );
            } else {
                assert!(
                    matches!(outcome, Err(BindError::Group)),
                    "{bdf}: {outcome:?}"
                );
                assert!(without_effects(&binder), "{bdf}");
            }
        }
    }
    let fixture = Fixture::new(4096);
    let posture = iommu_mode(&fixture);
    unreadable_group(&fixture, BDF);
    let binder = new_binder(&fixture);
    assert!(matches!(
        bind_volume(&binder, VOLUME, posture),
        Err(BindError::Group)
    ));
    assert!(without_effects(&binder));
    let failing = || {
        Ok::<_, std::io::Error>(
            [Ok(BDF.into()), Err(std::io::Error::other("iteration"))].into_iter(),
        )
    };
    for guest_iommu in [false, true] {
        assert!(matches!(
            sole_member(failing(), BDF, guest_iommu),
            Err(BindError::Group)
        ));
    }
}

/// Owner A holds a device's lock across its ownership check, its record's
/// publication and its driver move; at each boundary owner B's bind of the
/// same device, given A's directory, refuses with `Lock`, writes no driver
/// attribute, changes no neighbor entry and publishes no record. Once A
/// releases the lock after its publication or its move, B's bind refuses on
/// A's record. The publication and move boundaries hold A's record on disk,
/// the move boundary also A's override write, so B reaches the device lock
/// before it could read that record.
#[test]
fn a_contending_owner_cannot_publish_a_device_another_owner_s_bind_holds() {
    let (template, metadata) = (Fixture::new(4096), FakeMetadata::new());
    let recorder = new_binder(&template);
    let records = [true, false].map(|volume| {
        let manifest = Fixture::manifest_of(&template.host);
        recorder
            .bind(&request(volume, !volume, &metadata, &manifest, &[]))
            .unwrap();
        let text = fs::read_to_string(mappings_path(&template.state_dir())).unwrap();
        recorder.release(&[]).unwrap();
        text
    });
    type Boundary = fn(&Fixture, &Path, &str, &str);
    let boundaries: [(&str, bool, Boundary); 3] = [
        ("ownership check", false, |_, _, _, _| {}),
        ("publication", true, |_, a, _, record| {
            record_at(mappings_path(a), record).unwrap()
        }),
        ("move", true, |f, a, bdf, record| {
            record_at(mappings_path(a), record).unwrap();
            f.file(
                &format!("sys/bus/pci/devices/{bdf}/driver_override"),
                "vfio-pci\n",
            );
        }),
    ];
    for ((bdf, volume), record) in [(BDF, true), (ENI_BDF, false)].into_iter().zip(&records) {
        for (name, recorded, boundary) in boundaries {
            let fixture = Fixture::new(4096);
            stale_gateway(&fixture);
            let owner_a = fixture.root.join("owner-a");
            owner_dir(&owner_a).unwrap();
            let held = fixture.lock_device(bdf);
            boundary(&fixture, &owner_a, bdf, record);
            let owner_b = new_binder(&fixture);
            let manifest = Fixture::manifest_of(&fixture.host);
            let others = [owner_a.clone()];
            let request = request(volume, !volume, &metadata, &manifest, &others);
            let refused = owner_b.bind(&request);
            assert!(
                matches!(refused, Err(BindError::Lock(_))),
                "{bdf} at A's {name}: {refused:?}"
            );
            assert!(without_effects(&owner_b), "{bdf} at A's {name}");
            drop(held);
            if !recorded {
                continue;
            }
            let refused = owner_b.bind(&request);
            assert!(
                matches!(&refused, Err(BindError::OtherOwner { bdf: found, state_dir, .. }) if found == bdf && *state_dir == owner_a),
                "{bdf} after A's {name}: {refused:?}"
            );
            assert!(without_effects(&owner_b), "{bdf} after A's {name}");
        }
    }
}

/// The bytes of every file under `dir`, by path, so a test can compare a
/// state tree before and after an operation.
fn snapshot(dir: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    let mut pending = vec![dir.to_owned()];
    while let Some(at) = pending.pop() {
        for entry in fs::read_dir(&at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                files.push((path.clone(), fs::read(&path).unwrap()));
            }
        }
    }
    files.sort();
    files
}

/// Owner A publishes its record and dies before its driver moves; owner B,
/// configured without A's directory, then binds the devices. A's stale
/// release, given B's directory, refuses with `OtherOwner` before any
/// restore or group guard: B's record, the devices' drivers and overrides,
/// and the ENI's neighbor and network state are byte-identical afterwards,
/// and A's record stays. The schedule runs for the controller, the ENI and
/// both, and for an A that recorded both devices while B binds the ENI
/// alone.
#[test]
fn a_stale_release_leaves_another_owner_s_binding_intact() {
    let metadata = FakeMetadata::new();
    let schedules = [
        ((true, false), (true, false)),
        ((false, true), (false, true)),
        ((true, true), (true, true)),
        ((true, true), (false, true)),
    ];
    for ((a_volume, a_eni), (b_volume, b_eni)) in schedules {
        let case = (a_volume, a_eni, b_volume, b_eni);
        let fixture = Fixture::new(4096);
        let owner_a = new_binder(&fixture);
        let manifest = Fixture::manifest_of(&fixture.host);
        owner_a
            .bind(&request(a_volume, a_eni, &metadata, &manifest, &[]))
            .unwrap();
        let published = fs::read(mappings_path(&owner_a.state_dir)).unwrap();
        owner_a.release(&[]).unwrap();
        record_at(mappings_path(&owner_a.state_dir), &published).unwrap();
        let owner_b = Binder {
            state_dir: fixture.root.join("owner-b"),
            ..new_binder(&fixture)
        };
        owner_dir(&owner_b.state_dir).unwrap();
        owner_b
            .bind(&request(b_volume, b_eni, &metadata, &manifest, &[]))
            .unwrap();
        let state = || {
            (
                snapshot(&owner_b.state_dir),
                [BDF, ENI_BDF].map(|bdf| observed(&fixture, bdf)),
                snapshot(&fixture.root.join("neigh")),
                snapshot(&fixture.host.sys.join("class/net")),
            )
        };
        let effects = || {
            let kernel = &owner_a.kernel;
            (
                kernel.writes.borrow().len(),
                kernel.runs.borrow().len(),
                kernel.solicits.borrow().len(),
                kernel.group_opens.borrow().len(),
            )
        };
        let (before, logged) = (state(), effects());
        let refused = owner_a.release(std::slice::from_ref(&owner_b.state_dir));
        assert!(
            matches!(&refused, Err(BindError::OtherOwner { state_dir, .. }) if *state_dir == owner_b.state_dir),
            "{case:?}: {refused:?}"
        );
        assert_eq!(state(), before, "{case:?}");
        assert_eq!(
            effects(),
            logged,
            "{case:?}: the stale release writes, runs and opens nothing"
        );
        assert_eq!(
            fs::read(mappings_path(&owner_a.state_dir)).unwrap(),
            published
        );
        owner_b.release(&[]).unwrap();
        if b_volume {
            assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("nvme"));
        }
        if b_eni {
            assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
        }
    }
}

/// An owner whose own state directory appears among the other owners'
/// directories, as one shared list of every owner gives it, binds and
/// releases as though that entry were absent; the release, which finds the
/// owner's own record there, shows the skip.
#[test]
fn an_owner_s_own_directory_among_the_others_is_skipped() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let (metadata, manifest) = (FakeMetadata::new(), Fixture::manifest_of(&fixture.host));
    let others = [fixture.root.join("owner-2"), fixture.state_dir()];
    owner_dir(&others[0]).unwrap();
    binder
        .bind(&request(true, true, &metadata, &manifest, &others))
        .unwrap();
    binder.release(&others).unwrap();
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("nvme"));
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
}

#[test]
fn a_flock_on_a_device_s_sysfs_directory_gates_nothing() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let held = [BDF, ENI_BDF].map(|bdf| {
        let directory = fs::File::open(fixture.host.pci(bdf)).unwrap();
        directory.try_lock().unwrap();
        directory
    });
    bind_eni(&binder, Some(VOLUME), &FakeMetadata::new()).unwrap();
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("vfio-pci"));
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("vfio-pci"));
    binder.release(&[]).unwrap();
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("nvme"));
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
    drop(held);
}

#[test]
fn a_device_lock_directory_open_to_others_or_a_linked_lock_refuses() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let locks = fixture.device_locks();
    let refused = |binder: &Binder<FakeKernel>| {
        let result = bind_volume(binder, VOLUME, ALLOWLISTED);
        assert!(matches!(result, Err(BindError::Lock(_))), "{result:?}");
        assert!(untouched(binder), "no driver write");
        assert!(!mappings_path(&fixture.state_dir()).exists());
    };
    fs::create_dir_all(&locks).unwrap();
    for mode in [0o755, 0o710, 0o701] {
        fs::set_permissions(&locks, fs::Permissions::from_mode(mode)).unwrap();
        refused(&binder);
    }
    fs::set_permissions(&locks, fs::Permissions::from_mode(0o700)).unwrap();
    symlink(
        fixture.root.join("elsewhere"),
        locks.join(format!("{BDF}.lock")),
    )
    .unwrap();
    refused(&binder);
    assert!(
        !fixture.root.join("elsewhere").exists(),
        "the link is not followed"
    );
    fs::remove_file(locks.join(format!("{BDF}.lock"))).unwrap();
    let real = fixture.root.join("real-locks");
    fs::rename(&locks, &real).unwrap();
    symlink(&real, &locks).unwrap();
    refused(&binder);
    fs::remove_file(&locks).unwrap();
    bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    assert_eq!(
        fs::metadata(&locks).unwrap().permissions().mode() & 0o777,
        0o700,
        "a missing directory is created private"
    );
}

/// A regular file where the device lock directory belongs fails the lock
/// with the directory creation's `AlreadyExists`, before any driver write
/// or record.
#[test]
fn a_file_in_place_of_the_device_lock_directory_fails_with_its_creation_error() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let locks = fixture.device_locks();
    fs::create_dir_all(locks.parent().unwrap()).unwrap();
    fs::write(&locks, "").unwrap();
    let result = bind_volume(&binder, VOLUME, ALLOWLISTED);
    assert!(
        matches!(&result, Err(BindError::Lock(error)) if error.kind() == io::ErrorKind::AlreadyExists),
        "{result:?}"
    );
    assert!(untouched(&binder), "no driver write");
    assert!(!mappings_path(&fixture.state_dir()).exists());
}

/// The three cases below stand under a base that the rule admits, and each holds its path to the rule while
/// its shared directory is private: the refusal is then that directory's one mode, on a host whose temporary
/// directory others can write as on any other.
#[test]
fn a_state_dir_under_a_shared_directory_is_refused_at_that_directory() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::under(&private_base(), 4096);
    let shared = fixture.root.join("shared");
    let state_dir = shared.join("run");
    fs::create_dir_all(&state_dir).unwrap();
    let shared = fs::canonicalize(&shared).unwrap();
    fs::set_permissions(&state_dir, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o700)).unwrap();
    // SAFETY: reads the effective user ID.
    let owner = unsafe { libc::geteuid() };
    assert_eq!(
        private_state_dir(&state_dir, owner),
        Ok(()),
        "the control: the private chain passes"
    );
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).unwrap();
    assert_eq!(private_state_dir(&state_dir, owner), Err(shared));
}

#[test]
fn a_state_dir_reached_through_a_link_in_a_shared_directory_is_refused_there() {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let fixture = Fixture::under(&private_base(), 4096);
    let private = fixture.root.join("private").join("run");
    let shared = fixture.root.join("shared");
    for directory in [&private, &shared] {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)
            .unwrap();
    }
    symlink(&private, shared.join("run")).unwrap();
    // SAFETY: reads the effective user ID.
    let owner = unsafe { libc::geteuid() };
    assert_eq!(
        private_state_dir(&shared.join("run"), owner),
        Ok(()),
        "the control: the private chain and its link pass"
    );
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).unwrap();
    assert_eq!(
        private_state_dir(&shared.join("run"), owner),
        Err(fs::canonicalize(&shared).unwrap())
    );
}

/// A link on the way to the state directory that sits in a directory other
/// users can write is refused there, also when the path reaches it through
/// an earlier link (`private_state_dir`: only root or the owner can "retarget
/// a link on the way to it"). The given path is a link in a private
/// directory to `shared/hop`, itself a link to the private state directory.
/// The check refuses a shared temporary directory, so the fixture goes under
/// a private directory below the home directory, and the only directory on
/// either path that other users can write is `shared`.
///
/// The fixture sets the mode of each directory it makes, so the premise
/// holds under any umask of the test process: a default mode leaves the
/// group's write bit under a umask of `0o002`, and the check refuses
/// `private` before `shared` is opened up. Of the host the case rests on the
/// chain above the fixture: each directory that stands from the root down to
/// `.tmp` in the home directory, or in the working directory where `HOME` is
/// unset, is owned by root or this user and writable by neither its group
/// nor others.
#[test]
fn a_state_dir_reached_through_a_second_link_in_a_shared_directory_is_refused_there() {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let private_dir = |dir: &Path| {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .unwrap();
    };
    let base = std::env::var_os("HOME")
        .map_or_else(
            || std::env::current_dir().unwrap(),
            std::path::PathBuf::from,
        )
        .join(".tmp/kestrike-binder-tests");
    // SAFETY: reads the effective user ID.
    let owner = unsafe { libc::geteuid() };
    prepare_state_dir(&base, owner).unwrap();
    let root = crate::scratch::own_dir(&base, "second-link", 0o700);
    prepare_state_dir(&root, owner).unwrap();
    let private = root.join("private");
    let run = private.join("run");
    private_dir(&run);
    let shared = root.join("shared");
    private_dir(&shared);
    symlink(&run, shared.join("hop")).unwrap();
    let entry = private.join("entry");
    symlink(shared.join("hop"), &entry).unwrap();
    // Premise: with `shared` still private, both chains and the link pass.
    let premise = private_state_dir(&entry, owner);
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).unwrap();
    let checked = private_state_dir(&entry, owner);
    let refused = fs::canonicalize(&shared).unwrap();
    fs::remove_dir_all(&root).unwrap();
    assert_eq!(premise, Ok(()), "premise: the private fixture passes");
    assert_eq!(checked, Err(refused));
}

#[test]
fn release_fails_when_the_restored_override_cannot_be_read_back() {
    use std::os::unix::fs::PermissionsExt;
    // The readback failure below is a mode bit, which root reads through.
    // SAFETY: reads the effective user ID.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    // The kernel accepts the override write; its readback fails.
    let override_file = fixture.host.pci(BDF).join("driver_override");
    fs::set_permissions(&override_file, fs::Permissions::from_mode(0o200)).unwrap();
    assert!(matches!(
        binder.release(&[]),
        Err(BindError::Step {
            step: "restore",
            ..
        })
    ));
    assert!(mappings_path(&fixture.state_dir()).exists());
    fs::set_permissions(&override_file, fs::Permissions::from_mode(0o600)).unwrap();
}

#[test]
fn preparing_a_state_dir_creates_nothing_through_a_shared_directory() {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let fixture = Fixture::under(&private_base(), 4096);
    let private = fixture.root.join("private");
    let shared = fixture.root.join("shared");
    for directory in [&private, &shared] {
        fs::DirBuilder::new().mode(0o700).create(directory).unwrap();
    }
    // Another user plants a link where the operator's path has a missing component.
    symlink(&private, shared.join("state")).unwrap();
    // SAFETY: reads the effective user ID.
    let owner = unsafe { libc::geteuid() };
    assert_eq!(
        private_state_dir(&shared.join("state"), owner),
        Ok(()),
        "the control: the private chain and its link pass"
    );
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).unwrap();
    let error = prepare_state_dir(&shared.join("state").join("run"), owner).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(
        !private.join("run").exists(),
        "nothing is created where the link points"
    );
}

/// The first entry on the way from the root to `path` that `owner` owns: the one the walk refuses where it
/// trusts no entry of `owner`.
fn carrier(path: &Path, owner: u32) -> &Path {
    use std::os::unix::fs::MetadataExt;
    let mut entries: Vec<&Path> = path.ancestors().collect();
    entries.reverse();
    let owned = |entry: &&Path| fs::symlink_metadata(entry).unwrap().uid() == owner;
    entries.into_iter().find(owned).unwrap()
}

fn aliased(owner: u32) -> Vec<u32> {
    let mut ids = vec![owner];
    if owner != 0 {
        ids.push(0);
    }
    ids
}

fn euid() -> u32 {
    // SAFETY: `geteuid` has no caller preconditions.
    unsafe { libc::geteuid() }
}

pub(super) fn private_base() -> std::path::PathBuf {
    let base = std::env::var_os("HOME")
        .map_or_else(
            || std::env::current_dir().unwrap(),
            std::path::PathBuf::from,
        )
        .join(".tmp/kestrike-binder-tests");
    prepare_state_dir(&base, euid()).unwrap();
    fs::canonicalize(&base).unwrap()
}

fn private_scratch(name: &str) -> super::fixture::ReplayScratch {
    super::fixture::ReplayScratch::create(&private_base(), name)
}

/// The controls' overflow user ID. `chown` treats `u32::MAX`, `(uid_t)-1`, as a request to keep a file's owner.
const UNBORNE: u32 = u32::MAX;

fn nfs(_: std::os::fd::BorrowedFd<'_>) -> io::Result<super::local_fs::Magic> {
    Ok(0x6969)
}

const RAMFS_MAGIC: super::local_fs::Magic = 0x8584_58f6;

fn ramfs(_: std::os::fd::BorrowedFd<'_>) -> io::Result<super::local_fs::Magic> {
    Ok(RAMFS_MAGIC)
}

fn tmpfs(_: std::os::fd::BorrowedFd<'_>) -> io::Result<super::local_fs::Magic> {
    Ok(libc::TMPFS_MAGIC)
}

fn unreadable_type(_: std::os::fd::BorrowedFd<'_>) -> io::Result<super::local_fs::Magic> {
    Err(io::Error::from_raw_os_error(libc::EIO))
}

fn vanished_type(_: std::os::fd::BorrowedFd<'_>) -> io::Result<super::local_fs::Magic> {
    Err(io::Error::from_raw_os_error(libc::ENOENT))
}

#[test]
fn the_client_host_page_lists_the_walk_s_local_file_system_types() {
    let page = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/client-host.md");
    let page =
        fs::read_to_string(&page).unwrap_or_else(|error| panic!("{}: {error}", page.display()));
    let listed = |row: &str| {
        let hex = row.split('`').find_map(|cell| cell.strip_prefix("0x"))?;
        let kind = super::local_fs::Magic::from_str_radix(hex, 16).expect("a row's `f_type`");
        let name = row.split('|').nth(1).expect("a row's file system");
        Some((name.trim().to_owned(), kind))
    };
    let rows = page.lines().filter(|line| line.starts_with('|'));
    let mut listed: Vec<_> = rows.filter_map(listed).collect();
    let named: [(&str, super::local_fs::Magic); 7] = [
        ("tmpfs", libc::TMPFS_MAGIC),
        ("ext2, ext3, ext4", libc::EXT4_SUPER_MAGIC),
        ("XFS", libc::XFS_SUPER_MAGIC),
        ("Btrfs", libc::BTRFS_SUPER_MAGIC),
        ("F2FS", libc::F2FS_SUPER_MAGIC),
        ("bcachefs", libc::BCACHEFS_SUPER_MAGIC),
        ("overlayfs", libc::OVERLAYFS_SUPER_MAGIC),
    ];
    let mut named: Vec<_> = named.map(|(name, kind)| (name.to_owned(), kind)).to_vec();
    let mut local = super::local_fs::LOCAL.to_vec();
    let mut numbers: Vec<_> = listed.iter().map(|(_, kind)| *kind).collect();
    listed.sort_unstable();
    named.sort_unstable();
    numbers.sort_unstable();
    local.sort_unstable();
    assert_eq!(numbers, local, "the page's table against the walk's list");
    assert_eq!(listed, named, "each row's name beside its number");
}

#[test]
fn a_refused_state_directory_carries_its_path_and_the_check_it_failed() {
    use super::binder::{PathFault, StateDirFault, StateDirRefusal};
    use std::os::unix::fs::PermissionsExt;
    let scratch = private_scratch("refusal");
    let root = scratch.path();
    let owner = euid();
    let refused = |state: &Path, owner: u32| {
        let error = prepare_state_dir(state, owner).unwrap_err();
        let refusal = StateDirRefusal::of(&error).expect("the error carries its refusal");
        let fault = match refusal.fault() {
            StateDirFault::Untrusted(fault) | StateDirFault::Unexamined(fault, _) => Ok(*fault),
            StateDirFault::Create(made) => Err(made.kind()),
        };
        (error.kind(), refusal.path().to_owned(), fault)
    };
    let shared = root.join("shared");
    fs::create_dir(&shared).unwrap();
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).unwrap();
    let denied = io::ErrorKind::PermissionDenied;
    assert_eq!(
        refused(&shared.join("state"), owner),
        (denied, shared.clone(), Ok(PathFault::Writable(0o777)))
    );
    let state = root.join("state");
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    if owner != 0 {
        let other = owner.wrapping_add(1);
        let carried = carrier(&state, owner).to_owned();
        assert_eq!(
            refused(&state, other),
            (denied, carried, Ok(PathFault::Owner(owner)))
        );
    } else if std::os::unix::fs::chown(&state, Some(1), None).is_ok() {
        let answer = refused(&state, 0);
        std::os::unix::fs::chown(&state, Some(0), None).unwrap();
        assert_eq!(answer, (denied, state.clone(), Ok(PathFault::Owner(1))));
    }
    {
        let _overflow = StandInOverflow::holding(root, &format!("{owner}\n"));
        let carried = carrier(&state, owner).to_owned();
        assert_eq!(
            refused(&state, owner),
            (denied, carried, Ok(PathFault::Overflow(owner)))
        );
    }
    let unanswered = |errno| io::Error::from_raw_os_error(errno).kind();
    // A type the rule refuses is read at the root, the first entry the walk opens; a read that fails
    // stops the walk there, which names the path it was given.
    let slash = Path::new("/");
    for (reader, kind, at, fault) in [
        (
            nfs as super::binder::TypeReader,
            denied,
            slash,
            PathFault::FileSystem(0x6969),
        ),
        (ramfs, denied, slash, PathFault::FileSystem(RAMFS_MAGIC)),
        (
            unreadable_type,
            unanswered(libc::EIO),
            state.as_path(),
            PathFault::Unread,
        ),
        (
            vanished_type,
            io::ErrorKind::Other,
            state.as_path(),
            PathFault::Unread,
        ),
    ] {
        super::binder::STAND_IN_TYPE.set(Some(reader));
        let answer = refused(&state, owner);
        super::binder::STAND_IN_TYPE.set(None);
        assert_eq!(answer, (kind, at.to_owned(), Ok(fault)));
    }
    let (one, two) = (root.join("one"), root.join("two"));
    symlink(&two, &one).unwrap();
    symlink(&one, &two).unwrap();
    let looped = unanswered(libc::ELOOP);
    assert_eq!(
        refused(&one, owner),
        (looped, one.clone(), Ok(PathFault::Unresolved))
    );
    let below_a_loop = one.join("state");
    assert_eq!(
        refused(&below_a_loop, owner),
        (looped, below_a_loop.clone(), Ok(PathFault::Unread))
    );
    let file = root.join("file");
    fs::write(&file, b"").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    let exists = io::ErrorKind::AlreadyExists;
    assert_eq!(refused(&file, owner), (exists, file.clone(), Err(exists)));
    let below = file.join("state");
    let not_a_directory = io::ErrorKind::NotADirectory;
    assert_eq!(
        refused(&below, owner),
        (not_a_directory, below.clone(), Ok(PathFault::Unread))
    );
    let deeper = file.join("upper").join("state");
    assert_eq!(
        refused(&deeper, owner),
        (not_a_directory, deeper.clone(), Ok(PathFault::Unread))
    );
    let made = prepare_state_dir(&below, owner).unwrap_err();
    assert_eq!(
        made.to_string(),
        format!(
            "{}: {}",
            below.display(),
            io::Error::from_raw_os_error(libc::ENOTDIR)
        ),
        "a level below a regular file is refused with its path and its lookup's error"
    );
    assert!(fs::symlink_metadata(&file).unwrap().is_file());
    let source = std::error::Error::source(made.get_ref().unwrap()).unwrap();
    assert_eq!(
        source
            .downcast_ref::<io::Error>()
            .map(io::Error::raw_os_error),
        Some(Some(libc::ENOTDIR))
    );
    let inside = Path::new("/proc/self/cwd");
    let trusted = super::binder::Trusted::read(owner).unwrap();
    // Under the stand-in every descriptor reports tmpfs, a type of the rule's list, as on a host where
    // `/proc` is no process file system: the name `/proc` alone refuses the entry, ahead of its owner.
    for reader in [None, Some(tmpfs as super::binder::TypeReader)] {
        super::binder::STAND_IN_TYPE.set(reader);
        let walked = trusted.canonical(inside);
        super::binder::STAND_IN_TYPE.set(None);
        let refusal = walked.expect_err("the walk refuses an entry below /proc");
        assert_eq!(
            (refusal.path.as_path(), refusal.fault),
            (Path::new("/proc"), PathFault::Proc),
            "the type read by the stand-in: {}",
            reader.is_some()
        );
    }
    let shown = prepare_state_dir(&file, owner).unwrap_err().to_string();
    assert_eq!(
        shown,
        io::Error::from_raw_os_error(libc::EEXIST).to_string()
    );
}

#[test]
fn a_preparation_whose_call_answers_eio_is_refused_with_the_entry_and_that_error() {
    use super::binder::{EIO_AFTER, PathFault, StateDirFault, StateDirRefusal};
    use std::os::unix::fs::PermissionsExt;
    let scratch = private_scratch("unexamined");
    let state = scratch.path().join("state");
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    let link = scratch.path().join("link");
    symlink(&state, &link).unwrap();
    let cause = io::Error::from_raw_os_error(libc::EIO);
    let line = |entry: &Path| format!("{}: {cause}", entry.display());
    let mut steps = Vec::new();
    for target in [&state, &link] {
        for call in 0.. {
            EIO_AFTER.set(Some(call));
            let prepared = prepare_state_dir(target, euid());
            if EIO_AFTER.take().is_some() {
                prepared.expect("a run whose every call answers passes");
                break;
            }
            let error = prepared.expect_err("a run with a failed call is refused");
            let refusal = StateDirRefusal::of(&error).expect("the error carries its refusal");
            let StateDirFault::Unexamined(step, unanswered) = refusal.fault() else {
                panic!("call {call} of {target:?}: {error}");
            };
            assert_eq!(unanswered.raw_os_error(), Some(libc::EIO), "call {call}");
            assert_eq!(
                (error.kind(), error.to_string()),
                (cause.kind(), line(refusal.path())),
                "call {call} of {target:?}"
            );
            assert_eq!(
                refusal.path(),
                target,
                "call {call} names the directory the run was given"
            );
            steps.push((target, *step));
        }
    }
    let failed = |target, step| {
        let of = |(at, failed): &(&std::path::PathBuf, PathFault)| *at == target && *failed == step;
        steps.iter().filter(|run| of(run)).count()
    };
    // A run makes one lookup and two walks, and a walk opens each entry and reads its type and its metadata.
    assert_eq!(
        failed(&state, PathFault::Unread),
        1 + 6 * state.ancestors().count(),
        "{steps:?}"
    );
    assert_eq!(failed(&state, PathFault::Unresolved), 0, "{steps:?}");
    assert!(failed(&link, PathFault::Unresolved) > 0, "{steps:?}");
    let made = state.join("made");
    for (lookup, level) in [&made, &state].into_iter().enumerate() {
        EIO_AFTER.set(Some(lookup));
        let refused = prepare_state_dir(&made, euid()).unwrap_err();
        assert_eq!(EIO_AFTER.take(), None, "the lookup of {level:?} was failed");
        assert_eq!(refused.to_string(), line(level));
        assert!(
            fs::symlink_metadata(&made).is_err(),
            "nothing is made behind a failed lookup of {level:?}"
        );
    }
    // A failed step keeps its error ahead of any judgment by the spelling: under a spelling that begins with
    // `/proc`, the lookup, and the open, the metadata and the type of `/` and of `/proc`, each fail the run
    // with the call's error. A rule that sorted by the spelling first would answer a refusal by rule there.
    let through = Path::new("/proc/self/root").join(state.strip_prefix("/").unwrap());
    for call in 0.. {
        EIO_AFTER.set(Some(call));
        let error = prepare_state_dir(&through, euid()).expect_err("a path through /proc");
        let refusal = StateDirRefusal::of(&error).expect("the error carries its refusal");
        if EIO_AFTER.take().is_some() {
            let by_rule = matches!(refusal.fault(), StateDirFault::Untrusted(PathFault::Proc));
            assert_eq!(
                (by_rule, call),
                (true, 7),
                "(a run whose every call answers is refused by rule, the calls ahead of that rule): {error}"
            );
            break;
        }
        assert!(
            matches!(refusal.fault(), StateDirFault::Unexamined(_, failed) if failed.raw_os_error() == Some(libc::EIO)),
            "call {call} under a spelling through /proc: {error}"
        );
    }
}

/// When the overflow UID equals the effective UID or 0, the two path-returning checks report the first path entry
/// with that UID, starting at the root. `prepare_state_dir` returns `PermissionDenied` naming that entry. With
/// [`UNBORNE`] as the ID, all three admit the directory.
#[test]
fn the_state_dir_rule_refuses_an_owner_that_reads_as_the_overflow_user_id() {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let scratch = private_scratch("overflow");
    let state = scratch.path().join("state");
    fs::DirBuilder::new().mode(0o700).create(&state).unwrap();
    let owner = euid();
    let judged = |overflow: u32| {
        let _overflow = StandInOverflow::holding(scratch.path(), &format!("{overflow}\n"));
        (
            private_state_dir(&state, owner),
            super::binder::private_canonical(&state, owner).map(drop),
            prepare_state_dir(&state, owner).map_err(|error| (error.kind(), error.to_string())),
        )
    };
    assert_eq!(
        judged(UNBORNE),
        (Ok(()), Ok(()), Ok(())),
        "the control: (private_state_dir, private_canonical, \
         prepare_state_dir) with an overflow user ID no file carries"
    );
    for overflow in aliased(owner) {
        let refused = carrier(&state, overflow).to_owned();
        assert_eq!(
            judged(overflow),
            (
                Err(refused.clone()),
                Err(refused.clone()),
                Err((
                    io::ErrorKind::PermissionDenied,
                    format!(
                        "{} must be root's or the owner's, writable by them alone, on a local file system type",
                        refused.display()
                    )
                ))
            ),
            "(private_state_dir, private_canonical, prepare_state_dir) with \
             the overflow user ID {overflow}"
        );
    }
    let rooted = 4242;
    let root = fs::symlink_metadata("/").unwrap();
    assert_eq!(
        (root.uid(), root.mode() & 0o022),
        (0, 0),
        "the premise: / is root's and neither its group nor others can write it"
    );
    let _overflow = StandInOverflow::holding(scratch.path(), &format!("{rooted}\n"));
    let slash = Path::new("/");
    assert_eq!(
        (
            private_state_dir(slash, rooted),
            super::binder::private_canonical(slash, rooted).map(drop),
            prepare_state_dir(slash, rooted).map_err(|error| error.kind()),
        ),
        (Ok(()), Ok(()), Ok(())),
        "(private_state_dir, private_canonical, prepare_state_dir) of root's / \
         with an expected owner equal to the overflow user ID"
    );
}

/// When an owner on the path reads as the overflow user ID, `prepare_state_dir` refuses and leaves the nearest
/// existing ancestor empty. With [`UNBORNE`] as the ID, it creates every missing level.
#[test]
fn a_preparation_refused_for_an_owner_that_reads_as_the_overflow_user_id_creates_nothing() {
    use std::os::unix::fs::DirBuilderExt;
    let scratch = private_scratch("overflow");
    let base = scratch.path().join("base");
    fs::DirBuilder::new().mode(0o700).create(&base).unwrap();
    let state = base.join("missing").join("state");
    let owner = euid();
    let entries = || {
        fs::read_dir(&base)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>()
    };
    let prepared = |overflow: u32| {
        let _overflow = StandInOverflow::holding(scratch.path(), &format!("{overflow}\n"));
        prepare_state_dir(&state, owner).map_err(|error| (error.kind(), error.to_string()))
    };
    for overflow in aliased(owner) {
        let refused = carrier(&base, overflow);
        assert_eq!(
            (prepared(overflow), entries()),
            (
                Err((
                    io::ErrorKind::PermissionDenied,
                    format!(
                        "{} must be root's or the owner's, writable by them alone, on a local file system type",
                        refused.display()
                    )
                )),
                Vec::new()
            ),
            "(the preparation, the entries of its nearest existing ancestor) with the overflow user ID \
             {overflow}"
        );
    }
    assert_eq!(
        (prepared(UNBORNE), state.is_dir()),
        (Ok(()), true),
        "the control: (the preparation, its directory standing) with an overflow user ID no file carries"
    );
}

/// When the overflow UID file is absent or malformed, the two path-returning checks report the directory itself,
/// and `prepare_state_dir` returns the read's error kind and leaves the state directory's nearest existing ancestor
/// empty.
#[test]
fn the_state_dir_rule_refuses_where_the_overflow_user_id_is_unread_or_malformed() {
    use std::os::unix::fs::DirBuilderExt;
    let scratch = private_scratch("overflow");
    let base = scratch.path().join("base");
    fs::DirBuilder::new().mode(0o700).create(&base).unwrap();
    let state = base.join("state");
    let owner = euid();
    let judged = |overflow: StandInOverflow| {
        let judged = (
            private_state_dir(&base, owner),
            super::binder::private_canonical(&base, owner).map(drop),
            prepare_state_dir(&state, owner).map_err(|error| {
                (
                    error.kind(),
                    super::OverflowUserRefusal::of(&error).is_some(),
                )
            }),
            fs::read_dir(&base).unwrap().count(),
        );
        drop(overflow);
        judged
    };
    let refused = || Err(base.clone());
    assert_eq!(
        judged(StandInOverflow::reading(&scratch.path().join("absent"))),
        (
            refused(),
            refused(),
            Err((io::ErrorKind::NotFound, true)),
            0
        ),
        "(private_state_dir, private_canonical, prepare_state_dir, the entries \
         of the preparation's nearest existing ancestor) with an absent overflow user ID file"
    );
    for text in ["", "65534", "65534\n\n", " 65534\n", "-1\n", "4294967296\n"] {
        assert_eq!(
            judged(StandInOverflow::holding(scratch.path(), text)),
            (
                refused(),
                refused(),
                Err((io::ErrorKind::InvalidData, true)),
                0
            ),
            "(private_state_dir, private_canonical, prepare_state_dir, the \
             entries of the preparation's nearest existing ancestor) with the overflow user ID text {text:?}"
        );
    }
}

/// A path through the process file system leads to another directory for another process, so the rule refuses
/// the first entry it opens there by the file system type that the entry's descriptor reports, ahead of any
/// owner: `/proc/self/root/<directory>` is refused at `/proc`, though the directory behind the link passes
/// the rule by its own path. The walk stops there: it opens `/` and `/proc` and nothing behind them.
#[test]
fn a_path_through_procfs_is_refused_at_proc() {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    use std::path::PathBuf;
    let scratch = private_scratch("procfs");
    let state = scratch.path().join("state");
    fs::DirBuilder::new().mode(0o700).create(&state).unwrap();
    let owner = euid();
    assert_eq!(
        private_state_dir(&state, owner),
        Ok(()),
        "the premise: the directory passes the rule by its own path"
    );
    let through = Path::new("/proc/self/root").join(state.strip_prefix("/").unwrap());
    let place = |path: &Path| {
        let entry = fs::metadata(path).unwrap();
        (entry.dev(), entry.ino())
    };
    assert_eq!(
        place(&through),
        place(&state),
        "the premise: the path through /proc/self/root leads to the same directory"
    );
    let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    super::binder::OPENED.set(Some(Box::new({
        let opened = opened.clone();
        move |entry: &Path| opened.borrow_mut().push(entry.to_owned())
    })));
    let refused = private_state_dir(&through, owner);
    super::binder::OPENED.set(None);
    assert_eq!(refused, Err(PathBuf::from("/proc")));
    assert_eq!(
        *opened.borrow(),
        [PathBuf::from("/"), PathBuf::from("/proc")],
        "the entries the walk opened"
    );
}

/// A preparation makes each missing level as an entry of the directory it judged and holds, so the level
/// stands in the judged directory whatever its path names by then. An act behind the hold of the nearest
/// existing ancestor, where the kernel's answer for its spelling and the walk's end are held to be one
/// directory, renames that ancestor away and gives its name to another private directory: a
/// preparation that made the levels by their paths would make them in the planted directory. The path leads
/// into the planted directory by then, where no state directory stands, so the preparation is refused.
#[test]
fn a_preparation_makes_each_missing_level_below_the_directory_it_judged() {
    use std::os::unix::fs::DirBuilderExt;
    let scratch = private_scratch("held-parent");
    let [judged, planted, aside] =
        ["judged", "planted", "aside"].map(|name| scratch.path().join(name));
    for directory in [&judged, &planted] {
        fs::DirBuilder::new().mode(0o700).create(directory).unwrap();
    }
    let state = judged.join("missing").join("state");
    let swapped = super::replay_control::ahead_of("held", {
        let (judged, aside) = (judged.clone(), aside.clone());
        move || {
            fs::rename(&judged, &aside).unwrap();
            fs::rename(&planted, &judged).unwrap();
        }
    });
    let prepared = prepare_state_dir(&state, euid()).map_err(|error| error.kind());
    drop(swapped);
    assert!(aside.is_dir(), "the premise: the act ran");
    assert_eq!(
        (
            fs::read_dir(&judged).unwrap().count(),
            aside.join("missing").join("state").is_dir(),
            prepared,
        ),
        (0, true, Err(io::ErrorKind::NotFound)),
        "(the entries of the planted directory, which took the judged directory's name; the levels made in \
         the judged directory; the preparation, whose path leads to no state directory by then)"
    );
}

/// The closing walk of a preparation ends at a directory. The act is the one of the case above, behind the
/// hold of the nearest existing ancestor, and the
/// planted directory holds `missing/state` as a private regular file: the closing walk admits the file's
/// owner and mode, and a preparation that dropped the entry's kind there would answer success over a state
/// directory that is a file.
#[test]
fn a_preparation_whose_path_ends_at_a_file_by_its_close_is_refused() {
    use std::os::unix::fs::DirBuilderExt;
    let scratch = private_scratch("closing-kind");
    let [judged, planted, aside] =
        ["judged", "planted", "aside"].map(|name| scratch.path().join(name));
    for directory in [&judged, &planted, &planted.join("missing")] {
        fs::DirBuilder::new().mode(0o700).create(directory).unwrap();
    }
    record_at(planted.join("missing").join("state"), b"").unwrap();
    let state = judged.join("missing").join("state");
    let swapped = super::replay_control::ahead_of("held", {
        let (judged, aside) = (judged.clone(), aside.clone());
        move || {
            fs::rename(&judged, &aside).unwrap();
            fs::rename(&planted, &judged).unwrap();
        }
    });
    let prepared = prepare_state_dir(&state, euid()).map_err(|error| error.kind());
    drop(swapped);
    assert!(
        aside.is_dir() && state.is_file(),
        "the premise: the act ran, so the path ends at the planted file"
    );
    assert_eq!(prepared, Err(io::ErrorKind::AlreadyExists));
}

/// The kernel resolves the spelling of a preparation once, and a spelling it declines is refused with the
/// lookup's error and nothing made. The walk reads each link's text itself, so it passes a link that the
/// kernel follows for nobody, as on a mount with `nosymfollow`, for which the stand-in answers: a
/// preparation that went by the walk alone would take a standing link at the end as the directory and make
/// a missing level below a link. The twin of each row, where the kernel follows the link, is prepared.
#[test]
fn a_preparation_over_a_spelling_the_kernel_declines_is_refused_and_makes_nothing() {
    use super::binder::UNFOLLOWED;
    use std::os::unix::fs::DirBuilderExt;
    let scratch = private_scratch("declined");
    let (target, link) = (scratch.path().join("target"), scratch.path().join("link"));
    fs::DirBuilder::new().mode(0o700).create(&target).unwrap();
    symlink(&target, &link).unwrap();
    let declined = format!(
        "{}: {}",
        link.display(),
        io::Error::from_raw_os_error(libc::ELOOP)
    );
    for (state, row) in [
        (link.clone(), "a standing link at the end"),
        (link.join("made"), "a missing level below a link"),
    ] {
        UNFOLLOWED.set(Some(libc::ELOOP));
        let refused = prepare_state_dir(&state, euid()).map_err(|error| error.to_string());
        assert_eq!(
            (
                refused,
                UNFOLLOWED.take(),
                fs::read_dir(&target).unwrap().count()
            ),
            (Err(declined.clone()), None, 0),
            "{row}: (the preparation, the lookup left unmade, the entries of the link's target)"
        );
        let followed = prepare_state_dir(&state, euid()).map_err(|error| error.to_string());
        assert_eq!(followed, Ok(()), "{row}: the twin");
    }
    assert!(target.join("made").is_dir(), "the twin made its level");
}

/// A level is made where the kernel would make it, and fails as the kernel's creation does elsewhere. The
/// kernel makes no directory under a spelling that ends in `.` behind a missing name, and none over a
/// dangling link: each expected errno is the answer of the kernel's own `mkdir` over the same spelling. A
/// maker that took the spelling's last name and made it below the held directory would make `new` for
/// `new/.` and succeed, and one that walked a standing entry ahead of its kind would answer the walk's
/// missing target for the link. The act plants the link at the end of the walk of the nearest existing
/// ancestor, behind the lookup that found the level missing.
///
/// For `new/.` each call names the spelling it was given and tells the kernel's errno. A making tells it as
/// the creation's failure, which the bind command prints as the error alone: a making that told the walk's
/// failed lookup there would have the command print the cause and the remedy of a directory that could not
/// be read. A preparation tells it as the lookup its walk of the level failed at.
#[test]
fn a_level_the_kernel_would_not_make_fails_as_its_creation_does() {
    use std::os::unix::fs::DirBuilderExt;
    let scratch = private_scratch("unmade-level");
    let base = scratch.path().join("base");
    fs::DirBuilder::new().mode(0o700).create(&base).unwrap();
    let kind = |made: io::Result<()>| made.map_err(|error| error.kind());

    let dotted = base.join("new").join(".");
    let by_the_kernel =
        fs::create_dir(&dotted).expect_err("the kernel makes nothing under `new/.`");
    let errno = by_the_kernel.raw_os_error();
    let prepared = prepare_state_dir(&dotted, euid()).map_err(|error| told(&error));
    let made = super::binder::make_state_dir(&dotted, euid()).map_err(|error| told(&error));
    assert_eq!(
        (prepared, made, base.join("new").exists()),
        (
            Err((dotted.clone(), "unexamined", errno)),
            Err((dotted.clone(), "create", errno)),
            false
        ),
        "(a preparation of `new/.`, a making of it, `new` stands afterwards)"
    );

    let (link, state) = (base.join("missing"), base.join("missing").join("state"));
    let planted = super::replay_control::ahead_of("walkEnd", {
        let (absent, link) = (base.join("absent"), link.clone());
        move || symlink(absent, link).unwrap()
    });
    let prepared = kind(prepare_state_dir(&state, euid()));
    drop(planted);
    let made = kind(super::binder::make_state_dir(&link, euid()));
    assert_eq!(
        (prepared, made, base.join("absent").exists()),
        (
            kind(fs::create_dir(&link)),
            Err(io::ErrorKind::AlreadyExists),
            false
        ),
        "(a preparation whose level became a dangling link, a making over that link, the link's target \
         stands afterwards)"
    );
}

/// The entry a refused call names, the kind of its fault and the errno of the fault's cause.
fn told(error: &io::Error) -> (std::path::PathBuf, &'static str, Option<i32>) {
    use super::binder::{StateDirFault, StateDirRefusal};
    let refusal = StateDirRefusal::of(error).expect("the error carries its refusal");
    let (fault, errno) = match refusal.fault() {
        StateDirFault::Create(made) => ("create", made.raw_os_error()),
        StateDirFault::Unexamined(_, cause) => ("unexamined", cause.raw_os_error()),
        StateDirFault::Untrusted(_) => ("untrusted", None),
    };
    (refusal.path().to_owned(), fault, errno)
}

/// A level is made in no directory that the kernel does not resolve the level's spelling to. Over
/// `new/../n1/child`, with `new` missing and `n1` a link to a private directory, the lookups ahead of the
/// first level stop at the missing `new`, so the kernel is asked of the base alone, and behind `new` the
/// creation of `n1` finds the link standing. The stand-in answers as a mount that follows no link does: it
/// declines each spelling through `n1` and resolves every other as it stands. A preparation that took the
/// standing `n1` by its own walk, which reads the link's text itself, would make `child` in the link's
/// target and refuse only at its close. The kernel's own creation by the path stops at `n1` with `EEXIST`,
/// and the target holds no `child`; `new`, which stands ahead of the link, is made. In the twin, where the
/// kernel follows the link, `child` is made in the target.
#[test]
fn a_level_is_made_in_no_directory_the_kernel_declines_to_reach() {
    use super::binder::DECLINED;
    use std::os::unix::fs::DirBuilderExt;
    let scratch = private_scratch("declined-detour");
    let (base, target) = (scratch.path().join("base"), scratch.path().join("target"));
    for directory in [&base, &target] {
        fs::DirBuilder::new().mode(0o700).create(directory).unwrap();
    }
    symlink(&target, base.join("n1")).unwrap();
    let through = base.join("new").join("..").join("n1");
    let state = through.join("child");
    DECLINED.set(vec![
        (through.clone(), libc::ELOOP),
        (state.clone(), libc::ELOOP),
    ]);
    let refused = prepare_state_dir(&state, euid());
    DECLINED.take();
    assert_eq!(
        (
            fs::read_dir(&target).unwrap().count(),
            refused.map_err(|error| told(&error)),
            base.join("new").is_dir(),
        ),
        (0, Err((through, "create", Some(libc::EEXIST))), true),
        "(the entries of the link's target, the preparation, `new` stands afterwards)"
    );
    let followed = prepare_state_dir(&state, euid()).map_err(|error| error.to_string());
    assert_eq!(
        (followed, target.join("child").is_dir()),
        (Ok(()), true),
        "the twin: (the preparation, `child` stands in the link's target)"
    );
}

/// A preparation closes at the directory it prepared. The act of the cases above runs behind the hold of the
/// nearest existing ancestor, and the planted directory holds `missing/state` as a private directory that
/// stands already: the levels are made in the held directory, and the closing walk and the kernel's lookup
/// both end at the planted directory's `state`, which the call neither made nor took. A close that held the
/// two ends together by their kind alone would answer success over it.
#[test]
fn a_preparation_closes_at_the_directory_it_prepared() {
    use std::os::unix::fs::DirBuilderExt;
    let scratch = private_scratch("closing-place");
    let [judged, planted, aside] =
        ["judged", "planted", "aside"].map(|name| scratch.path().join(name));
    let stood = planted.join("missing").join("state");
    for directory in [&judged, &planted, &planted.join("missing"), &stood] {
        fs::DirBuilder::new().mode(0o700).create(directory).unwrap();
    }
    let state = judged.join("missing").join("state");
    let swapped = super::replay_control::ahead_of("held", {
        let (judged, aside) = (judged.clone(), aside.clone());
        move || {
            fs::rename(&judged, &aside).unwrap();
            fs::rename(&planted, &judged).unwrap();
        }
    });
    let prepared = prepare_state_dir(&state, euid());
    drop(swapped);
    assert!(
        aside.is_dir() && state.is_dir(),
        "the premise: the act ran, so the path ends at the planted directory's `state`"
    );
    assert_eq!(
        (
            aside.join("missing").join("state").is_dir(),
            fs::read_dir(&state).unwrap().count(),
            prepared.map_err(|error| told(&error)),
        ),
        (
            true,
            0,
            Err((state.clone(), "unexamined", Some(libc::ESTALE)))
        ),
        "(the levels made in the held directory, the entries of the planted `state`, the preparation)"
    );
}

/// An admission closes at the directory its walk judged. The walk ends at a private directory, and an act at
/// its end, ahead of the kernel's lookup, renames the directory's parent away and gives its name to a
/// directory that holds a directory of the same name: an admission that held the two ends together by their
/// kind alone would admit a directory that no walk judged.
#[test]
fn an_admission_closes_at_the_directory_its_walk_judged() {
    use std::os::unix::fs::DirBuilderExt;
    let scratch = private_scratch("admit-place");
    let [judged, planted, aside] =
        ["judged", "planted", "aside"].map(|name| scratch.path().join(name));
    let state = judged.join("state");
    for directory in [&judged, &state, &planted, &planted.join("state")] {
        fs::DirBuilder::new().mode(0o700).create(directory).unwrap();
    }
    let swapped = super::replay_control::ahead_of("walkEnd", {
        let (judged, aside) = (judged.clone(), aside.clone());
        move || {
            fs::rename(&judged, &aside).unwrap();
            fs::rename(&planted, &judged).unwrap();
        }
    });
    let admitted = super::binder::admit_state_dir(&state, euid());
    drop(swapped);
    assert!(
        aside.join("state").is_dir() && state.is_dir(),
        "the premise: the act ran, so the path ends at the planted directory's `state`"
    );
    assert_eq!(
        admitted.map_err(|error| told(&error)),
        Err((state.clone(), "unexamined", Some(libc::ESTALE)))
    );
}

/// A relative path's level is made below the kernel's working directory or nowhere. The working directory
/// holds `state`. The walk of a relative path starts from the text of the working directory, for which the
/// stand-in answers the name of another private directory, which holds no `state`, as a directory mounted
/// over the working directory's name gives it. The kernel's own creation of `state` finds it standing and
/// makes nothing: a maker that made the level below the directory its walk started in would make `state`
/// in the other directory and answer success. The second row prepares two missing levels, and makes none in
/// the other directory.
#[test]
fn a_relative_level_is_made_in_no_other_directory_than_the_kernel_s() {
    use super::binder::{WORKING, make_state_dir};
    use std::ffi::OsString;
    use std::os::unix::fs::DirBuilderExt;
    let scratch = private_scratch("covered");
    let [working, cover] = ["working", "cover"].map(|name| scratch.path().join(name));
    for directory in [&working, &cover, &working.join("state")] {
        fs::DirBuilder::new().mode(0o700).create(directory).unwrap();
    }
    let names = |directory: &Path| {
        let entries = fs::read_dir(directory).unwrap();
        let mut names: Vec<OsString> = entries.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let owner = euid();
    type Call = fn(&Path, u32) -> io::Result<()>;
    let rows: [(&str, Call, &str); 2] = [
        ("state", make_state_dir as Call, "a making of `state`"),
        (
            "new/state",
            prepare_state_dir as Call,
            "a preparation of `new/state`",
        ),
    ];
    super::fixture::in_own_working_directory(|| {
        std::env::set_current_dir(&working).unwrap();
        for (relative, call, row) in rows {
            WORKING.set(Some(cover.clone()));
            let refused = call(Path::new(relative), owner);
            WORKING.take();
            assert_eq!(
                (
                    refused.map_err(|error| told(&error)),
                    names(&working),
                    names(&cover),
                ),
                (
                    Err((".".into(), "unexamined", Some(libc::ESTALE))),
                    vec![OsString::from("state")],
                    Vec::new(),
                ),
                "{row}: (the call, the working directory's entries, the other directory's entries)"
            );
        }
    });
}

/// A level that stands where a creation is asked is taken as the kernel's own creation by the path takes it,
/// whatever the creation answers, and keeps the error of its inspection. The lookups find `kept` missing
/// behind the missing `new`, and the creation of `kept` finds the directory standing. Each call of a
/// preparation is failed in turn: a run whose failed call is the read of the kind of the kernel's pin of
/// `kept`, or belongs to the walk of the standing `kept`, is
/// refused with that call's error, and a maker that answered the creation's `EEXIST` there would say that
/// `kept` is no directory. The stand-in then answers the creation of `kept` with `EPERM`, as a file system
/// may where a directory stands: the level is taken. Where no entry stands, the creation's error is the
/// call's.
#[test]
fn a_standing_level_keeps_its_inspection_s_error_and_is_taken_whatever_its_creation_answers() {
    use super::binder::{EIO_AFTER, make_state_dir};
    use super::held_directory::UNMADE;
    use std::os::unix::fs::DirBuilderExt;
    let scratch = private_scratch("standing-level");
    let base = scratch.path().join("base");
    let kept = base.join("kept");
    for directory in [&base, &kept] {
        fs::DirBuilder::new().mode(0o700).create(directory).unwrap();
    }
    let level = base.join("new").join("..").join("kept");
    let state = level.join("made");
    let unmake = || {
        for made in [kept.join("made"), base.join("new")] {
            let _ = fs::remove_dir(made);
        }
    };
    let mut named = 0;
    for call in 0.. {
        unmake();
        EIO_AFTER.set(Some(call));
        let prepared = prepare_state_dir(&state, euid());
        if EIO_AFTER.take().is_some() {
            prepared.expect("a run whose every call answers passes");
            break;
        }
        let (at, fault, errno) = told(&prepared.expect_err("a run with a failed call is refused"));
        assert_eq!(
            (fault, errno),
            ("unexamined", Some(libc::EIO)),
            "call {call}, whose refusal names {at:?}"
        );
        named += usize::from(at == level);
    }
    assert!(
        named > 1,
        "{named} runs name the standing level: the run that failed its lookup, and each that failed a call \
         of its walk"
    );

    type Call = fn(&Path, u32) -> io::Result<()>;
    let rows: [(&Path, Call, &str); 2] = [
        (kept.as_path(), make_state_dir as Call, "a making"),
        (
            level.as_path(),
            prepare_state_dir as Call,
            "a preparation through a detour",
        ),
    ];
    for (path, call, row) in rows {
        unmake();
        UNMADE.set(Some(("kept".into(), libc::EPERM)));
        let taken = call(path, euid());
        assert_eq!(
            (taken.map_err(|error| told(&error)), UNMADE.take()),
            (Ok(()), None),
            "{row}: (the call over a directory that stands, the creation left unasked)"
        );
    }
    let absent = base.join("absent");
    UNMADE.set(Some(("absent".into(), libc::EPERM)));
    let refused = make_state_dir(&absent, euid());
    assert_eq!(
        (
            refused.map_err(|error| told(&error)),
            fs::symlink_metadata(&absent).is_ok()
        ),
        (Err((absent.clone(), "create", Some(libc::EPERM))), false),
        "(a making where no entry stands, an entry stands afterwards)"
    );
}

/// A level that stands is taken only where the kernel resolves its spelling. The kernel is asked first, as a
/// creation by the path asks it what stands, and where it declines, nothing is made below the level. `kept`
/// is a private directory, found standing behind the missing `new`, and the stand-in declines its spelling
/// alone. An error by which the kernel says that the spelling leads to no entry leaves the creation's own
/// error: a missing name, an entry on the way that is no directory, a name longer than the file system
/// holds. `EACCES` is no such answer: the kernel may not search a directory on the way for this caller, and
/// has not said what stands behind it, so the lookup's error returns as a read that failed. A maker that
/// walked the standing level itself and went on would make `made` below it. One that told the `EACCES` as
/// the creation's `EEXIST` would have the bind command say that the directory is none and send its operator
/// to another directory than the one that holds the record; one that told an answer as a read that failed
/// would name no other directory for a name that nothing stands under.
#[test]
fn a_standing_level_whose_spelling_the_kernel_declines_gets_nothing_made_below_it() {
    use super::binder::DECLINED;
    use std::os::unix::fs::DirBuilderExt;
    let scratch = private_scratch("declined-level");
    let base = scratch.path().join("base");
    let kept = base.join("kept");
    for directory in [&base, &kept] {
        fs::DirBuilder::new().mode(0o700).create(directory).unwrap();
    }
    let level = base.join("new").join("..").join("kept");
    let state = level.join("made");
    let rows = [
        (libc::EACCES, "unexamined", libc::EACCES),
        (libc::ENOENT, "create", libc::EEXIST),
        (libc::ENOTDIR, "create", libc::EEXIST),
        (libc::ENAMETOOLONG, "create", libc::EEXIST),
    ];
    let told_for = |declined: i32| {
        let _ = fs::remove_dir(base.join("new"));
        DECLINED.set(vec![(level.clone(), declined)]);
        let refused = prepare_state_dir(&state, euid());
        DECLINED.take();
        (
            declined,
            fs::read_dir(&kept).unwrap().count(),
            refused.map_err(|error| told(&error)),
        )
    };
    assert_eq!(
        rows.map(|(declined, ..)| told_for(declined)),
        rows.map(|(declined, fault, errno)| (
            declined,
            0,
            Err((level.clone(), fault, Some(errno)))
        )),
        "(the lookup's errno, the entries of the standing level, the preparation) of each row"
    );
}

/// A lookup of a standing level that fails is no answer on what stands there. `kept` is a private directory
/// that stands, and the stand-in fails the kernel's resolution of its spelling alone: with `EIO`, as a read
/// that failed answers, and with `EMFILE`, as a process with no free descriptor is answered. A maker that
/// took a failed lookup for an entry that is no directory would answer the creation's `EEXIST`, and the bind
/// command would then send the operator to another directory than the one that holds the record.
#[test]
fn a_standing_level_whose_lookup_fails_is_a_directory_unread_and_no_failed_creation() {
    use super::binder::{DECLINED, make_state_dir};
    use std::os::unix::fs::DirBuilderExt;
    let scratch = private_scratch("unread-level");
    let base = scratch.path().join("base");
    let kept = base.join("kept");
    for directory in [&base, &kept] {
        fs::DirBuilder::new().mode(0o700).create(directory).unwrap();
    }
    let level = base.join("new").join("..").join("kept");
    type Call = fn(&Path, u32) -> io::Result<()>;
    let rows: [(&Path, std::path::PathBuf, Call, &str); 2] = [
        (&kept, kept.clone(), make_state_dir, "a making"),
        (
            &level,
            level.join("made"),
            prepare_state_dir,
            "a preparation through a detour",
        ),
    ];
    for errno in [libc::EIO, libc::EMFILE] {
        for (standing, path, call, row) in &rows {
            let _ = fs::remove_dir(base.join("new"));
            DECLINED.set(vec![(standing.to_path_buf(), errno)]);
            let refused = call(path, euid());
            DECLINED.take();
            assert_eq!(
                (
                    refused.map_err(|error| told(&error)),
                    fs::read_dir(&kept).unwrap().count()
                ),
                (Err((standing.to_path_buf(), "unexamined", Some(errno))), 0),
                "{row}, errno {errno}: (the call, the entries of the standing level)"
            );
        }
    }
}

#[test]
fn bind_refuses_before_any_write_when_the_original_override_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt;
    // The read failure below is a mode bit, which root reads through.
    // SAFETY: reads the effective user ID.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let fixture = Fixture::new(4096);
    let override_file = fixture.host.pci(BDF).join("driver_override");
    fs::set_permissions(&override_file, fs::Permissions::from_mode(0o200)).unwrap();
    let binder = new_binder(&fixture);
    assert!(matches!(
        bind_volume(&binder, VOLUME, ALLOWLISTED),
        Err(BindError::Identity(IdentityError::Attribute(
            "driver_override"
        )))
    ));
    assert!(untouched(&binder));
    assert!(!mappings_path(&fixture.state_dir()).exists());
    fs::set_permissions(&override_file, fs::Permissions::from_mode(0o600)).unwrap();
}

#[test]
fn a_relative_state_dir_is_checked_through_the_current_directory() {
    // SAFETY: reads the effective user ID.
    let owner = unsafe { libc::geteuid() };
    // The empty path that ends a relative path's ancestors is the current
    // directory, never a component to refuse.
    assert_ne!(
        private_state_dir(std::path::Path::new("."), owner),
        Err(std::path::PathBuf::new())
    );
}

#[test]
fn a_pid_namespace_other_than_the_initial_one_is_recognized() {
    let fixture = Fixture::new(4096);
    // A fixture file has an ordinary inode, not the initial namespace's.
    fixture.file("proc/self/ns/pid", "");
    assert_eq!(
        fixture
            .host
            .in_initial_pid_namespace()
            .map_err(|e| e.kind()),
        Ok(false)
    );
    // The answer for the real host depends on where the tests run; the probe itself must work.
    assert!(Host::system().in_initial_pid_namespace().is_ok());
}

/// The fixture's IOMMU mode: a guest IOMMU unit, VFIO's no-IOMMU mode off,
/// and a posture without the allowlist.
fn iommu_mode(fixture: &Fixture) -> VfioPosture {
    fs::create_dir(fixture.host.sys.join("class/iommu/dmar0")).unwrap();
    fixture.file(
        "sys/module/vfio/parameters/enable_unsafe_noiommu_mode",
        "N\n",
    );
    VfioPosture {
        allow_no_iommu: false,
    }
}

/// Release refuses with no driver write while a process holds the
/// controller's VFIO group, in no-IOMMU and in IOMMU mode. Once the group
/// is free, release opens the guard before its first write on the group's
/// node, `noiommu-<group>` or `<group>`, and the guard is still open there
/// when the device leaves `vfio-pci`.
#[test]
fn a_held_group_refuses_release_in_either_vfio_mode() {
    for iommu in [false, true] {
        let fixture = Fixture::new(4096);
        let posture = if iommu {
            iommu_mode(&fixture)
        } else {
            ALLOWLISTED
        };
        let binder = new_binder(&fixture);
        bind_volume(&binder, VOLUME, posture).unwrap();
        let name = if iommu {
            group_of(BDF).to_string()
        } else {
            format!("noiommu-{}", group_of(BDF))
        };
        let node = fixture.host.dev.join("vfio").join(name);
        let writes = binder.kernel.writes.borrow().len();
        fixture.hold(&node);
        assert!(matches!(binder.release(&[]), Err(BindError::VfioInUse)));
        assert_eq!(binder.kernel.writes.borrow().len(), writes, "no write");
        assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("vfio-pci"));
        fixture.unhold(&node);
        binder.kernel.group_opens.borrow_mut().clear();
        binder.release(&[]).unwrap();
        assert_eq!(
            *binder.kernel.group_opens.borrow(),
            [(node, writes)],
            "the guard opens before release's first write"
        );
        assert_eq!(
            *binder.kernel.guarded_unbinds.borrow(),
            [true],
            "the guard is open on its node at the unbind"
        );
        assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("nvme"));
    }
}

/// A guard that cannot be verified refuses release with no driver write:
/// an unreadable or non-numeric IOMMU group; sysfs naming neither or both
/// group devices, or a malformed or unreadable device number; a missing
/// node, a regular file, or another character device in its place; a
/// failed status request; and a group not viable or already in a
/// container. Release succeeds once the group checks out.
#[test]
fn an_unverifiable_group_guard_refuses_release() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    let group = group_of(BDF);
    let class = fixture.host.sys.join("class/vfio");
    let node = fixture.host.dev.join(format!("vfio/noiommu-{group}"));
    let link = fixture.host.pci(BDF).join("iommu_group");
    let target = fs::read_link(&link).unwrap();
    let writes = binder.kernel.writes.borrow().len();
    let refuses = |step: &str| {
        let refused = binder.release(&[]);
        assert!(
            matches!(&refused, Err(BindError::VfioGroup(at)) if *at == step),
            "{step}: {refused:?}"
        );
        assert_eq!(binder.kernel.writes.borrow().len(), writes, "{step}");
    };
    fs::remove_file(&link).unwrap();
    refuses("group");
    symlink("../iommu_groups/abc", &link).unwrap();
    refuses("group");
    fs::remove_file(&link).unwrap();
    symlink(&target, &link).unwrap();

    let named = class.join(format!("noiommu-{group}"));
    fs::rename(&named, class.join("absent")).unwrap();
    refuses("node");
    fs::rename(class.join("absent"), &named).unwrap();
    fixture.file(&format!("sys/class/vfio/{group}/dev"), "1:3\n");
    refuses("node");
    fs::remove_dir_all(class.join(group.to_string())).unwrap();
    fs::write(named.join("dev"), "one:three\n").unwrap();
    refuses("node");
    fs::remove_file(named.join("dev")).unwrap();
    fs::create_dir(named.join("dev")).unwrap();
    refuses("node");
    fs::remove_dir(named.join("dev")).unwrap();
    fs::write(named.join("dev"), "1:3\n").unwrap();

    fs::remove_file(&node).unwrap();
    refuses("node");
    fs::write(&node, "").unwrap();
    refuses("node");
    fs::remove_file(&node).unwrap();
    symlink("/dev/zero", &node).unwrap();
    refuses("node");
    fs::remove_file(&node).unwrap();
    symlink("/dev/null", &node).unwrap();

    for flags in [None, Some(0), Some(VIABLE | CONTAINER_SET)] {
        binder.kernel.group_status.replace(flags);
        refuses("status");
    }
    binder.kernel.group_status.replace(Some(VIABLE));
    binder.release(&[]).unwrap();
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("nvme"));
}

/// Release checks the running kernel and the loaded VFIO modules against
/// the recorded manifest before any driver write: a missing configuration,
/// an IOMMU class that cannot select the VFIO backend, another release, a
/// configuration whose digest differs, and an approved module loaded with
/// another `srcversion` refuse.
#[test]
fn release_refuses_a_running_kernel_the_record_does_not_approve() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    let writes = binder.kernel.writes.borrow().len();
    let config = fixture.root.join(format!("boot/config-{RELEASE}"));
    let approved = fs::read_to_string(&config).unwrap();
    let digest = super::wc::sha256(approved.as_bytes());
    type Edit = (fn(&Fixture), fn(&Fixture), WcError);
    let edits: [Edit; 5] = [
        (
            |f| fs::remove_file(f.root.join(format!("boot/config-{RELEASE}"))).unwrap(),
            |_| {},
            WcError::Kernel(KernelFault::ConfigUnread {
                release: RELEASE.into(),
                approved: digest.clone(),
            }),
        ),
        (
            |f| {
                let class = f.host.sys.join("class/iommu");
                fs::remove_dir(&class).unwrap();
                fs::write(&class, "").unwrap();
            },
            |f| {
                let class = f.host.sys.join("class/iommu");
                fs::remove_file(&class).unwrap();
                fs::create_dir(&class).unwrap();
            },
            WcError::Interface("iommu"),
        ),
        (
            |f| f.file("proc/sys/kernel/osrelease", "6.1.0-other\n"),
            |f| f.file("proc/sys/kernel/osrelease", &format!("{RELEASE}\n")),
            WcError::Kernel(KernelFault::Release {
                running: "6.1.0-other".into(),
                approved: RELEASE.into(),
            }),
        ),
        (
            |f| f.file(&format!("boot/config-{RELEASE}"), "CONFIG_IOMMUFD=y\n"),
            |_| {},
            WcError::Kernel(KernelFault::Digest {
                release: RELEASE.into(),
                computed: super::wc::sha256(b"CONFIG_IOMMUFD=y\n"),
                approved: digest.clone(),
            }),
        ),
        (
            |f| f.file("sys/module/vfio_pci/srcversion", "0000\n"),
            |f| f.file("sys/module/vfio_pci/srcversion", &format!("{SRCVERSION}\n")),
            WcError::Loaded("vfio_pci".into()),
        ),
    ];
    for (edit, undo, expected) in edits {
        edit(&fixture);
        let refused = binder.release(&[]);
        assert!(
            matches!(&refused, Err(BindError::Wc(error)) if *error == expected),
            "{refused:?}"
        );
        assert_eq!(binder.kernel.writes.borrow().len(), writes);
        undo(&fixture);
        fs::write(&config, &approved).unwrap();
    }
    binder.release(&[]).unwrap();
}

/// A recorded device release found unbound, and so did not guard, that
/// another actor binds to `vfio-pci` before its restore is refused with
/// `Changed` and no write for it: release unbinds from `vfio-pci` only the
/// devices whose group it holds. The record stays for a retry.
#[test]
fn release_unbinds_from_vfio_pci_only_a_device_it_guards() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, Some(VOLUME), &FakeMetadata::new()).unwrap();
    let pci = fixture.host.pci(ENI_BDF);
    binder
        .kernel
        .write(&pci.join("driver/unbind"), ENI_BDF)
        .unwrap();
    assert_eq!(observed(&fixture, ENI_BDF).0, None);
    let host = fixture.host.clone();
    binder.kernel.after_write.replace(Some((
        "nvme/bind",
        Box::new(move || {
            let probe = FakeKernel::new(&host);
            probe.write(&host.bind_file("vfio-pci"), ENI_BDF).unwrap();
        }),
    )));
    let writes = binder.kernel.writes.borrow().len();
    assert!(matches!(binder.release(&[]), Err(BindError::Changed)));
    assert!(
        binder.kernel.writes.borrow()[writes..]
            .iter()
            .all(|(path, value)| !path.contains(ENI_BDF) && value != ENI_BDF),
        "no write for the unguarded device"
    );
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("vfio-pci"));
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("nvme"));
    assert!(mappings_path(&fixture.state_dir()).exists());
    binder.release(&[]).unwrap();
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
}

/// Release reads a recorded device's driver from the name its `driver` link
/// ends in. A link whose name is outside UTF-8 names a driver release cannot
/// read, which is neither `vfio-pci`, the original driver nor none, so
/// release refuses before any write and keeps the record, as it does for the
/// same device on a third driver it can name. The control releases the
/// binding left on `vfio-pci`.
#[test]
fn release_refuses_a_recorded_device_whose_driver_name_it_cannot_read() {
    use std::os::unix::ffi::OsStrExt;
    let unreadable = std::ffi::OsStr::from_bytes(b"stub\xff");
    for third in [
        Some(std::ffi::OsStr::new("pci-stub")),
        Some(unreadable),
        None,
    ] {
        let fixture = Fixture::new(4096);
        bind_volume(&new_binder(&fixture), VOLUME, ALLOWLISTED).unwrap();
        let link = fixture.host.pci(BDF).join("driver");
        if let Some(third) = third {
            let driver = fixture.host.sys.join("bus/pci/drivers").join(third);
            fs::create_dir_all(&driver).unwrap();
            fs::remove_file(&link).unwrap();
            std::os::unix::fs::symlink(&driver, &link).unwrap();
        }
        let binder = new_binder(&fixture);
        let released = binder.release(&[]);
        let Some(third) = third else {
            released.unwrap();
            assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("nvme"));
            continue;
        };
        assert!(
            untouched(&binder),
            "{third:?}: release wrote {:?} and returned {released:?}",
            binder.kernel.writes.borrow()
        );
        assert!(released.is_err(), "{third:?}");
        assert_eq!(fs::read_link(&link).unwrap().file_name(), Some(third));
        assert!(mappings_path(&fixture.state_dir()).exists(), "{third:?}");
    }
}

/// The sibling for a `driver` entry release cannot read as a link: a read
/// error other than absence leaves the driver unknown, so release refuses
/// `NotRecorded` before any write and keeps the record. The premise is that
/// the entry exists and fails `read_link` with another error than
/// `NotFound`.
#[test]
fn release_refuses_a_recorded_device_whose_driver_link_it_cannot_read() {
    let fixture = Fixture::new(4096);
    bind_volume(&new_binder(&fixture), VOLUME, ALLOWLISTED).unwrap();
    let link = fixture.host.pci(BDF).join("driver");
    fs::remove_file(&link).unwrap();
    fs::write(&link, "vfio-pci\n").unwrap();
    let error = fs::read_link(&link).unwrap_err();
    assert_ne!(error.kind(), io::ErrorKind::NotFound, "{error}");
    let binder = new_binder(&fixture);
    let released = binder.release(&[]);
    assert!(
        untouched(&binder),
        "release wrote {:?} and returned {released:?}",
        binder.kernel.writes.borrow()
    );
    assert!(
        matches!(released, Err(BindError::NotRecorded(_))),
        "{released:?}"
    );
    assert!(mappings_path(&fixture.state_dir()).exists());
}

/// A missing or zero MTU and a `broadcast` without a valid address
/// refuse the ENI's bind before any driver write or record.
#[test]
fn an_unrecordable_mtu_or_broadcast_address_refuses_before_any_write() {
    type Edit = (fn(&Fixture, &FakeKernel), EniError);
    let edits: [Edit; 4] = [
        (
            |f, _| fs::remove_file(f.host.sys.join("class/net/ens6/mtu")).unwrap(),
            EniError::Unverifiable("mtu"),
        ),
        (
            |f, _| f.file("sys/class/net/ens6/mtu", "0\n"),
            EniError::Unverifiable("mtu"),
        ),
        (
            |_, kernel| {
                let unparsed = Address::inet("10.0.1.5", 24, "ens6").broadcast("10.0.1");
                fake_links::script_addresses(kernel, &fake_links::ens6(), &[unparsed]);
            },
            EniError::Unverifiable("addresses"),
        ),
        (
            |_, kernel| {
                let under = Address::inet("10.0.1.6", 24, "ens6")
                    .broadcast("10.0.1.5")
                    .flag("secondary");
                let addresses = [fake_links::ens6_address(), under];
                fake_links::script_addresses(kernel, &fake_links::ens6(), &addresses);
            },
            EniError::Unverifiable("broadcast"),
        ),
    ];
    for (edit, expected) in edits {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        edit(&fixture, &binder.kernel);
        let refused = bind_eni(&binder, Some(VOLUME), &FakeMetadata::new());
        assert!(
            matches!(&refused, Err(BindError::Eni(error)) if *error == expected),
            "{refused:?}"
        );
        assert!(untouched(&binder));
        assert!(!mappings_path(&fixture.state_dir()).exists());
    }
}

#[test]
fn an_eni_amazon_ec2_net_utils_policy_routes_refuses_before_any_write() {
    let main = "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003\n";
    let table = "default via 10.0.1.1 table 10001 proto dhcp metric 513\n\
                 10.0.1.0/24 table 10001 proto static scope link\n";
    let defaults = "0:\tfrom all lookup local\n32766:\tfrom all lookup main\n32767:\tfrom all lookup default\n";
    let rule = "10001:\tfrom 10.0.1.5 lookup 10001 proto static\n";
    for (routes, rules, expected) in [
        (
            format!("{main}{table}"),
            format!("{defaults}{rule}"),
            "routes",
        ),
        (main.to_owned(), format!("{defaults}{rule}"), "rules"),
    ] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let mut outputs = binder.kernel.outputs.borrow_mut();
        outputs.insert(
            "ip -4 -o route show table all dev ens6".into(),
            Some(routes),
        );
        outputs.insert("ip -4 -o rule show".into(), Some(rules));
        drop(outputs);
        let refused = bind_eni(&binder, Some(VOLUME), &FakeMetadata::new());
        assert!(
            matches!(&refused, Err(BindError::Eni(EniError::Unverifiable(detail))) if *detail == expected),
            "{refused:?}"
        );
        assert!(untouched(&binder));
        assert!(!mappings_path(&fixture.state_dir()).exists());
    }
}

#[test]
fn an_eni_network_state_changed_between_the_checks_refuses_the_move() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let mtu = fixture.host.sys.join("class/net/ens6/mtu");
    binder.kernel.after_write.replace(Some((
        "vfio-pci/bind",
        Box::new(move || fs::write(&mtu, "1500\n").unwrap()),
    )));
    let refused = bind_eni(&binder, Some(VOLUME), &FakeMetadata::new());
    assert!(matches!(refused, Err(BindError::Changed)), "{refused:?}");
    assert_eq!(
        observed(&fixture, BDF),
        (Some("nvme".into()), None),
        "the moved controller is restored"
    );
    assert_eq!(observed(&fixture, ENI_BDF), (Some("ena".into()), None));
    assert!(!mappings_path(&fixture.state_dir()).exists());
}

/// Release sets the recorded MTU, here 1500, before the link state and the
/// addresses; a failed MTU restore keeps the record with the controller
/// restored, and the retry completes.
#[test]
fn release_restores_the_recorded_mtu_first_and_keeps_the_record_on_failure() {
    let fixture = Fixture::new(4096);
    fixture.file("sys/class/net/ens6/mtu", "1500\n");
    let binder = new_binder(&fixture);
    let mappings = bind_eni(&binder, Some(VOLUME), &FakeMetadata::new()).unwrap();
    assert_eq!(mappings.eni.as_ref().unwrap().net.mtu.get(), 1500);
    let step = "ip link set dev if6 mtu 1500".to_owned();
    binder
        .kernel
        .outputs
        .borrow_mut()
        .insert(step.clone(), None);
    binder.kernel.runs.borrow_mut().clear();
    assert!(matches!(
        binder.release(&[]),
        Err(BindError::Step {
            step: "network",
            ..
        })
    ));
    assert_eq!(
        binder.kernel.runs.borrow().last(),
        Some(&step),
        "the network replay stops at the MTU"
    );
    assert!(mappings_path(&fixture.state_dir()).exists());
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("nvme"));
    binder.kernel.outputs.borrow_mut().remove(&step);
    binder.kernel.runs.borrow_mut().clear();
    binder.release(&[]).unwrap();
    assert_eq!(
        binder.kernel.runs.borrow()[2..5],
        [
            step,
            "ip link set dev if6 up".to_owned(),
            "ip addr replace 10.0.1.5/24 brd 10.0.1.255 metric 1003 dev if6".to_owned(),
        ]
    );
    assert!(!mappings_path(&fixture.state_dir()).exists());
}

/// A host with IPv6 disabled, whose `ip` fails every IPv6 route and rule
/// read, binds the ENI.
#[test]
fn a_bind_on_a_host_without_ipv6_admits_the_eni() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    assert!(!fixture.root.join("proc/thread-self/net/if_inet6").exists());
    let mut outputs = binder.kernel.outputs.borrow_mut();
    for listing in READ6 {
        outputs.insert(listing.into(), None);
    }
    drop(outputs);
    let bound = bind_eni(&binder, Some(VOLUME), &FakeMetadata::new());
    assert!(bound.is_ok(), "{bound:?}");
}

/// Replaces the fixture ENI's neighbor entries with a reachable peer and a
/// stale gateway, so a bind that reached its next hops would remove the
/// gateway's entry and solicit it.
pub(super) fn stale_gateway(fixture: &Fixture) {
    fixture.file(
        "neigh/ens6",
        &(neighbor_entry("10.0.1.9", Some("0a:00:00:00:01:09"), "REACHABLE")
            + &neighbor_entry("10.0.1.1", Some("0a:00:00:00:01:01"), "STALE")),
    );
}

/// Whether the binder's kernel saw no neighbor removal and no solicitation.
pub(super) fn neighbors_untouched(binder: &Binder<FakeKernel>) -> bool {
    binder.kernel.solicits.borrow().is_empty()
        && !binder
            .kernel
            .runs
            .borrow()
            .iter()
            .any(|run| run.contains("neigh flush"))
}

/// Runs `edit` between the ENI's two checks, on the binder's thread: the
/// fixture's neighbor file holds no gateway entry, so the bind's next-hop
/// resolution, which runs between the checks, solicits the gateway and
/// settles, and `edit` runs at that settle, after the first check read the
/// device's network state and before the second check reads it again.
pub(super) fn between_checks(
    fixture: &Fixture,
    binder: &Binder<FakeKernel>,
    edit: impl FnOnce() + 'static,
) {
    fixture.file(
        "neigh/ens6",
        &neighbor_entry("10.0.1.9", Some("0a:00:00:00:01:09"), "REACHABLE"),
    );
    binder
        .kernel
        .answers
        .borrow_mut()
        .insert(Ipv4Addr::new(10, 0, 1, 1), "0a:00:00:00:01:01");
    binder.kernel.on_settle.borrow_mut().push(Box::new(edit));
}

/// Binds the fixture's ENI alone through `metadata`.
fn bind_eni_through(
    binder: &Binder<FakeKernel>,
    metadata: &dyn super::metadata::Metadata,
) -> Result<Mappings, BindError> {
    let manifest = Fixture::manifest_of(&binder.host);
    binder.bind(&BindRequest {
        device: None,
        eni: Some(EniRequest {
            id: ENI,
            peers: &PEERS,
            metadata,
        }),
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    })
}

const SHOW_ADDR: &str = "ip -json -details -N addr show dev ens6";
const SHOW_ROUTE: &str = "ip -4 -o route show table all dev ens6";

fn ens6_listing(addresses: &[Address]) -> String {
    fake_links::addressed(&fake_links::ens6(), addresses)
}

/// The ENI's second check refuses with `Changed` and writes nothing when
/// the addresses, their listed order, a broadcast address, the routes, the
/// link state or the MTU changed after the first check. Reordered routes,
/// a moved lease countdown, a `linkdown` route flag and a changed carrier
/// flag still bind.
#[test]
fn the_eni_s_second_check_refuses_a_changed_network_state() {
    let leased = fake_links::ens6_address;
    let held = |address: &str, prefix: u32, flags: &[&str]| {
        (flags.iter()).fold(Address::inet(address, prefix, "ens6"), |address, flag| {
            address.flag(flag)
        })
    };
    let other = || held("10.0.2.5", 24, &["noprefixroute"]);
    let [six, seven] = ["10.0.1.6", "10.0.1.7"].map(|address| held(address, 24, &["secondary"]));
    let one = || ens6_listing(&[leased()]);
    let two = ens6_listing(&[leased(), other(), six.clone(), seven.clone()]);
    let two_later = ens6_listing(&[
        leased().lifetimes(2990, 2990),
        other(),
        six.clone(),
        seven.clone(),
    ]);
    assert_ne!(two_later, two, "premise: the lease countdown moved");
    // Each swap keeps every address, every route and each prefix's primary.
    let primaries_swapped = ens6_listing(&[other(), leased(), six.clone(), seven.clone()]);
    let secondaries_swapped = ens6_listing(&[leased(), other(), seven.clone(), six.clone()]);
    let second_six = held("10.0.2.6", 24, &["secondary", "noprefixroute"]);
    let across = [[&six, &second_six], [&second_six, &six]]
        .map(|[first, second]| ens6_listing(&[leased(), other(), first.clone(), second.clone()]));
    // 10.0.2.6 replaces 10.0.2.5 as the primary of 10.0.2.0/24. Both addresses carry `noprefixroute`, so the
    // promotion preserves the recorded main-table routes. The promotion changes `src` in the local-table
    // entries.
    let promoted = [
        [("10.0.2.5", false), ("10.0.2.6", true)],
        [("10.0.2.6", false), ("10.0.2.5", true)],
    ]
    .map(|pair| {
        let [first, second] = pair.map(|(address, secondary)| match secondary {
            true => held(address, 24, &["secondary", "noprefixroute"]),
            false => held(address, 24, &["noprefixroute"]),
        });
        ens6_listing(&[leased(), first, second])
    });
    // 10.0.1.0/25 shares its network address with the /24 of the leased address. The leased address stays
    // first while the two /25 addresses exchange roles.
    let nested = [["10.0.1.6", "10.0.1.7"], ["10.0.1.7", "10.0.1.6"]].map(|[first, second]| {
        let first = held(first, 25, &["noprefixroute"]);
        let second = held(second, 25, &["secondary", "noprefixroute"]);
        ens6_listing(&[leased(), first, second])
    });
    let routes =
        "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003\n10.9.0.0/16 via 10.0.1.1\n";
    let routes_reordered = "10.9.0.0/16 via 10.0.1.1 linkdown\n10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003\n";
    let bind_seeing = |addresses: [String; 2], second_routes: &str| {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let mut queued = binder.kernel.queued.borrow_mut();
        queued.insert(SHOW_ADDR.into(), addresses.map(Some).into());
        queued.insert(
            SHOW_ROUTE.into(),
            [Some(routes.to_owned()), Some(second_routes.to_owned())].into(),
        );
        drop(queued);
        let witness = Some(LOOPBACK_LOCAL.to_owned());
        (binder.kernel.outputs.borrow_mut()).insert(ROUTE_READ[1].to_owned(), witness);
        let bound = bind_eni_through(&binder, &FakeMetadata::new());
        (fixture, binder, bound)
    };
    let (_, _, bound) = bind_seeing([two.clone(), two_later], routes_reordered);
    assert!(bound.is_ok(), "{bound:?}");
    let removed = routes.lines().next().unwrap().to_owned() + "\n";
    let ip_cases = [
        ("an added address", [one(), two.clone()], routes),
        (
            "a prefix's secondary promoted to its primary",
            promoted,
            routes,
        ),
        (
            "a promotion in a longer prefix at the network address of the first address's prefix",
            nested,
            routes,
        ),
        (
            "the primaries of two prefixes swapped",
            [two.clone(), primaries_swapped],
            routes,
        ),
        (
            "two secondaries of one prefix swapped",
            [two, secondaries_swapped],
            routes,
        ),
        ("two secondaries of two prefixes swapped", across, routes),
        (
            "a changed broadcast address",
            [one(), ens6_listing(&[leased().broadcast("10.0.1.254")])],
            routes,
        ),
        ("a removed route", [one(), one()], removed.as_str()),
        (
            "the metadata's address replaced",
            [
                one(),
                ens6_listing(&[Address::inet("10.0.1.6", 24, "ens6")]),
            ],
            routes,
        ),
    ];
    for (case, addresses, second_routes) in ip_cases {
        let (fixture, binder, bound) = bind_seeing(addresses, second_routes);
        assert!(
            matches!(bound, Err(BindError::Changed)),
            "{case}: {bound:?}"
        );
        assert!(untouched(&binder), "{case}");
        assert!(!mappings_path(&fixture.state_dir()).exists(), "{case}");
    }
    type Edit = fn(&Path);
    let file_cases: [(&str, Edit); 2] = [
        ("the link set down", |sys| {
            fs::write(sys.join("class/net/ens6/flags"), "0x1002\n").unwrap();
        }),
        ("another MTU", |sys| {
            fs::write(sys.join("class/net/ens6/mtu"), "1500\n").unwrap();
        }),
    ];
    for (case, edit) in file_cases {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let sys = fixture.host.sys.clone();
        between_checks(&fixture, &binder, move || edit(&sys));
        let bound = bind_eni_through(&binder, &FakeMetadata::new());
        assert!(
            matches!(bound, Err(BindError::Changed)),
            "{case}: {bound:?}"
        );
        assert!(untouched(&binder), "{case}");
        assert!(!mappings_path(&fixture.state_dir()).exists(), "{case}");
    }
    // `IFF_RUNNING` follows the carrier; the link stays administratively up.
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let flags = fixture.host.sys.join("class/net/ens6/flags");
    between_checks(&fixture, &binder, move || {
        fs::write(flags, "0x1043\n").unwrap()
    });
    let bound = bind_eni_through(&binder, &FakeMetadata::new());
    assert!(bound.is_ok(), "a carrier flag: {bound:?}");
}

/// The second check repeats the first's refusals: a global IPv6 address, a
/// default route or a master added after the first check, or a network
/// state the second read cannot get, refuses with its own error and no
/// driver write.
#[test]
fn the_eni_s_second_check_repeats_its_refusals() {
    type Edit = fn(&Host);
    type Expected = fn(&BindError) -> bool;
    let cases: [(Edit, Expected); 4] = [
        (
            |host| {
                fs::write(
                    host.proc.join("thread-self/net/if_inet6"),
                    "20010db8000000000000000000000005 03 40 00 80 ens6\n",
                )
                .unwrap()
            },
            |e| matches!(e, BindError::Eni(EniError::Unverifiable("ipv6"))),
        ),
        (
            |host| {
                let path = host.proc.join("thread-self/net/route");
                let route = fs::read_to_string(&path).unwrap();
                fs::write(
                    path,
                    format!("{route}ens6\t00000000\t0101000A\t0003\t0\t0\t0\t00000000\t0\t0\t0\n"),
                )
                .unwrap();
            },
            |e| matches!(e, BindError::Eni(EniError::Management)),
        ),
        (
            |host| {
                symlink(
                    host.sys.join("class/net/ens5"),
                    host.sys.join("class/net/ens6/master"),
                )
                .unwrap()
            },
            |e| matches!(e, BindError::Eni(EniError::Unverifiable("master"))),
        ),
        (
            |host| fs::write(host.sys.join("class/net/ens6/flags"), "flags\n").unwrap(),
            |e| matches!(e, BindError::Eni(EniError::Unverifiable("flags"))),
        ),
    ];
    for (edit, expected) in cases {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let host = fixture.host.clone();
        between_checks(&fixture, &binder, move || edit(&host));
        let refused = bind_eni_through(&binder, &FakeMetadata::new()).unwrap_err();
        assert!(expected(&refused), "{refused:?}");
        assert!(untouched(&binder));
        assert!(!mappings_path(&fixture.state_dir()).exists());
    }
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let listed = ens6_listing(&[fake_links::ens6_address()]);
    binder
        .kernel
        .queued
        .borrow_mut()
        .insert(SHOW_ADDR.into(), [Some(listed), None].into());
    let refused = bind_eni_through(&binder, &FakeMetadata::new()).unwrap_err();
    assert!(
        matches!(refused, BindError::Eni(EniError::Unverifiable("ip"))),
        "{refused:?}"
    );
    assert!(untouched(&binder));
    assert!(!mappings_path(&fixture.state_dir()).exists());
}

/// The metadata must list exactly one valid IPv4 address for the ENI, inside
/// its subnet and on its device: none, two, a malformed one, one outside the
/// subnet and one the device lacks each refuse at the first check, before
/// any driver write and any record, the controller's too in a combined bind.
#[test]
fn the_eni_s_sole_metadata_address_must_be_on_its_device_and_subnet() {
    let path = "network/interfaces/macs/0a:11:22:33:44:55/local-ipv4s";
    let eni_only = [
        "",
        "10.0.1.5\n10.0.1.6\n",
        "10.0.1.x",
        "10.0.2.5",
        "10.0.1.8",
    ]
    .map(|a| (a, None));
    let combined = ["10.0.1.x", "10.0.1.8"].map(|a| (a, Some(VOLUME)));
    for (addresses, volume) in eni_only.into_iter().chain(combined) {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        // The device carries the second listed address and the
        // out-of-subnet one too, so only the count and the subnet checks
        // refuse them.
        binder.kernel.outputs.borrow_mut().insert(
            SHOW_ADDR.into(),
            Some(ens6_listing(&[
                fake_links::ens6_address(),
                Address::inet("10.0.1.6", 24, "ens6"),
                Address::inet("10.0.2.5", 24, "ens6"),
            ])),
        );
        let metadata = FakeMetadata::new();
        metadata
            .0
            .lock()
            .unwrap()
            .insert(path.into(), addresses.into());
        let manifest = Fixture::manifest_of(&binder.host);
        let refused = binder
            .bind(&BindRequest {
                device: volume.map(DeviceRequest::ebs),
                eni: Some(EniRequest {
                    id: ENI,
                    peers: &PEERS,
                    metadata: &metadata,
                }),
                posture: ALLOWLISTED,
                wc: &manifest,
                others: &[],
            })
            .unwrap_err();
        assert!(
            matches!(refused, BindError::Eni(EniError::Attribute("local-ipv4s"))),
            "{addresses:?}: {refused:?}"
        );
        assert!(untouched(&binder), "{addresses:?} {volume:?}");
        assert!(!mappings_path(&fixture.state_dir()).exists());
    }
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let metadata = FakeMetadata::new();
    metadata
        .0
        .lock()
        .unwrap()
        .insert(path.into(), "10.0.1.5\n".into());
    assert!(
        bind_eni_through(&binder, &metadata).is_ok(),
        "a trailing newline"
    );
}

/// In a combined bind the controller moves before the ENI's second check; a
/// changed ENI refuses with no ENI driver write, the controller is restored
/// under the lock the bind holds and the record removed, and a restore that
/// fails keeps the record and reports `Unrestored`.
#[test]
fn a_combined_bind_refused_by_the_eni_restores_the_controller() {
    for restore_fails in [false, true] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let sys = fixture.host.sys.clone();
        between_checks(&fixture, &binder, move || {
            fs::write(sys.join("class/net/ens6/mtu"), "1500\n").unwrap()
        });
        let metadata = FakeMetadata::new();
        let probe = std::rc::Rc::new(std::cell::RefCell::new(None));
        if restore_fails {
            binder.kernel.fail.replace(Some("nvme/bind"));
        } else {
            let (locks, keep) = (fixture.device_locks(), probe.clone());
            binder.kernel.after_write.replace(Some((
                "nvme/bind",
                Box::new(move || {
                    *keep.borrow_mut() =
                        Some(DeviceLock::acquire(&locks, BDF).map_err(|error| error.kind()));
                }),
            )));
        }
        let manifest = Fixture::manifest_of(&binder.host);
        let refused = binder.bind(&BindRequest {
            device: Some(DeviceRequest::ebs(VOLUME)),
            eni: Some(EniRequest {
                id: ENI,
                peers: &PEERS,
                metadata: &metadata,
            }),
            posture: ALLOWLISTED,
            wc: &manifest,
            others: &[],
        });
        assert!(
            binder
                .kernel
                .writes
                .borrow()
                .iter()
                .all(|(path, _)| !path.contains(ENI_BDF)),
            "no ENI driver write"
        );
        assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
        if restore_fails {
            let Err(BindError::Unrestored(errors)) = refused else {
                panic!("a failed restore: {refused:?}");
            };
            assert!(matches!(errors.0, BindError::Changed));
            assert!(mappings_path(&fixture.state_dir()).exists());
        } else {
            assert!(matches!(refused, Err(BindError::Changed)), "{refused:?}");
            assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("nvme"));
            assert!(!mappings_path(&fixture.state_dir()).exists());
            assert!(
                matches!(
                    probe.borrow_mut().take(),
                    Some(Err(std::io::ErrorKind::WouldBlock))
                ),
                "the rollback restores the controller under the lock the bind holds"
            );
        }
    }
}

/// A guest's emulated controller: QEMU's NVMe model and PCI identity.
pub(super) const GUEST: ControllerIdentity = ControllerIdentity {
    model: "QEMU NVMe Ctrl",
    pci: (0x1b36, 0x0010),
};

/// The fixture with its volume's controller retyped as [`GUEST`].
pub(super) fn guest_fixture() -> Fixture {
    let fixture = Fixture::new(4096);
    fixture.file(
        "sys/class/nvme/nvme1/model",
        &format!("{:<40}\n", GUEST.model),
    );
    fixture.file(&format!("sys/bus/pci/devices/{BDF}/vendor"), "0x1b36\n");
    fixture.file(&format!("sys/bus/pci/devices/{BDF}/device"), "0x0010\n");
    fixture
}

/// A binder over `fixture` whose host expects `controller`.
pub(super) fn guest_binder(
    fixture: &Fixture,
    controller: ControllerIdentity,
) -> Binder<FakeKernel> {
    Binder {
        host: fixture.host.clone().expecting(controller),
        ..new_binder(fixture)
    }
}

/// The one identity a test host expects governs both resolution and
/// release: under [`GUEST`] the guest's controller binds and releases
/// through the production binder, and the default EBS identity refuses
/// it before any driver write.
#[test]
fn a_test_identity_binds_and_releases_the_controller_the_default_identity_refuses() {
    let fixture = guest_fixture();
    assert_eq!(
        fixture.host.resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::KindModel {
            kind: DeviceKind::Ebs,
            read: Some(GUEST.model.to_owned())
        })
    );
    let default = new_binder(&fixture);
    assert!(matches!(
        bind_volume(&default, VOLUME, ALLOWLISTED),
        Err(BindError::Identity(IdentityError::KindModel {
            kind: DeviceKind::Ebs,
            ..
        }))
    ));
    assert!(untouched(&default));

    let binder = guest_binder(&fixture, GUEST);
    let mappings = bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    assert_eq!(mappings.nvme.as_ref().unwrap().bdf, BDF);
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("vfio-pci"));
    binder.release(&[]).unwrap();
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("nvme"));
    assert!(!mappings_path(&fixture.state_dir()).exists());
}

/// Release authorizes each recorded address from the host's current
/// expected identity and the controller's current PCI identity: a host
/// expecting another identity, or a guest controller whose PCI identity
/// changed before release, refuses with `NotRecorded`, keeps the record and
/// leaves every driver unwritten.
#[test]
fn release_requires_the_current_controller_to_match_the_expected_identity() {
    for change in [
        |fixture: &Fixture| guest_binder(fixture, ControllerIdentity::EBS),
        |fixture: &Fixture| {
            fixture.file(&format!("sys/bus/pci/devices/{BDF}/device"), "0x0011\n");
            guest_binder(fixture, GUEST)
        },
    ] {
        let fixture = guest_fixture();
        bind_volume(&guest_binder(&fixture, GUEST), VOLUME, ALLOWLISTED).unwrap();
        let binder = change(&fixture);
        assert!(matches!(
            binder.release(&[]),
            Err(BindError::NotRecorded(_))
        ));
        assert!(untouched(&binder));
        assert!(mappings_path(&fixture.state_dir()).exists());
        assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("vfio-pci"));
    }
}

/// Under the test identity, a controller of another model or PCI identity,
/// or a volume ID matching no controller's serial, resolves to the same
/// refusals the EBS identity gives, and an EBS volume's controller is
/// refused too.
#[test]
fn the_test_identity_refuses_a_wrong_model_pci_identity_or_serial() {
    let host = |fixture: &Fixture| fixture.host.clone().expecting(GUEST);
    let model = guest_fixture();
    model.file("sys/class/nvme/nvme1/model", "QEMU NVMe Ctrl 2\n");
    assert_eq!(
        host(&model).resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::KindModel {
            kind: DeviceKind::Ebs,
            read: Some("QEMU NVMe Ctrl 2".to_owned())
        })
    );
    let vendor = guest_fixture();
    vendor.file(&format!("sys/bus/pci/devices/{BDF}/vendor"), "0x1d0f\n");
    assert_eq!(
        host(&vendor).resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::KindPci {
            kind: DeviceKind::Ebs,
            read: Some((0x1d0f, GUEST.pci.1))
        })
    );
    let serial = guest_fixture();
    assert_eq!(
        host(&serial).resolve(&DeviceRequest::ebs("vol-0123456789abcdef1")),
        Err(IdentityError::NotFound)
    );
    assert!(host(&serial).resolve(&DeviceRequest::ebs(VOLUME)).is_ok());
    let ebs = Fixture::new(4096);
    assert_eq!(
        host(&ebs).resolve(&DeviceRequest::ebs(VOLUME)),
        Err(IdentityError::KindModel {
            kind: DeviceKind::Ebs,
            read: Some(ControllerIdentity::EBS.model.to_owned())
        }),
        "the test identity replaces the EBS identity"
    );
}

/// A record a successful bind writes is one release reads: the bind either
/// refuses a controller at an address outside the mappings reader's
/// canonical spelling before any write, or records it so release restores
/// it. Linux prints a PCI domain above `0xffff` in five hexadecimal digits.
#[test]
fn a_bind_records_only_a_device_address_release_reads_back() {
    const WIDE: &str = "10000:00:1e.0";
    const WIDE_VOLUME: &str = "vol0bbbbbbbbbbbbbbbbb";
    let fixture = Fixture::new(4096);
    fixture.controller("nvme2", WIDE, WIDE_VOLUME, 4096);
    let binder = new_binder(&fixture);
    let path = mappings_path(&fixture.state_dir());
    match bind_volume(&binder, WIDE_VOLUME, ALLOWLISTED) {
        Err(_) => {
            assert!(untouched(&binder), "a refused bind writes no attribute");
            assert!(!path.exists(), "a refused bind leaves no record");
        }
        Ok(mappings) => {
            let read = Mappings::read(&path);
            let released = binder.release(&[]);
            assert!(
                matches!(&read, Ok(found) if *found == mappings) && released.is_ok(),
                "the record the bind wrote reads as {read:?}, release returns {released:?}, \
                 and the controller stays on {:?}",
                observed(&fixture, WIDE)
            );
            assert_eq!(observed(&fixture, WIDE), (Some("nvme".into()), None));
        }
    }
}

/// A process that holds the volume's namespace open moves its descriptor, in
/// each of the bind's two in-use checks, to a partition it adds after that
/// check listed the partitions: in the first, from the namespace to `p2`; in
/// the second, from `p2` through the namespace to `p3`. The namespace is in
/// use at every instant of the bind. Each handoff happens while that check's
/// walk reads the uptime, a FIFO here, before it reads any descriptor table.
#[test]
fn a_volume_handed_to_a_new_partition_during_each_check_is_refused() {
    use std::ffi::CString;
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;
    let fixture = Fixture::new(4096);
    let (dev, block) = (
        fixture.host.dev.clone(),
        fixture.host.sys.join("block/nvme1n1"),
    );
    let table = fixture.host.proc.join("4242/fd");
    fixture.open(4242, &dev.join("nvme1n1"));
    assert_eq!(
        fs::read_link(table.join("3")).unwrap(),
        dev.join("nvme1n1"),
        "premise"
    );
    let uptime = fixture.host.proc.join("uptime");
    let fifo = |path: &Path| {
        let _ = fs::remove_file(path);
        let text = CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: `text` is a NUL-terminated string that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(text.as_ptr(), 0o600) }, 0);
    };
    fifo(&uptime);
    let writer = {
        let uptime = uptime.clone();
        std::thread::spawn(move || {
            let add = |partition: &str| {
                fs::create_dir_all(block.join(partition).join("holders")).unwrap();
                fs::write(dev.join(partition), "").unwrap();
            };
            let first = fs::OpenOptions::new().write(true).open(&uptime);
            add("nvme1n1p2");
            symlink(dev.join("nvme1n1p2"), table.join("4")).unwrap();
            fs::remove_file(table.join("3")).unwrap();
            fifo(&uptime);
            drop(first.map(|mut sink| sink.write_all(b"100.00 400.00\n")));
            let second = fs::OpenOptions::new().write(true).open(&uptime);
            symlink(dev.join("nvme1n1"), table.join("5")).unwrap();
            fs::remove_file(table.join("4")).unwrap();
            add("nvme1n1p3");
            symlink(dev.join("nvme1n1p3"), table.join("6")).unwrap();
            fs::remove_file(table.join("5")).unwrap();
            drop(second.map(|mut sink| sink.write_all(b"100.00 400.00\n")));
        })
    };
    let binder = new_binder(&fixture);
    let bound = bind_volume(&binder, VOLUME, ALLOWLISTED).map(drop);
    // A bind that stopped before a walk releases the writer here. The
    // writer replaces the FIFO once, so a reader of each one stays open
    // until the writer ends.
    let mut readers = Vec::new();
    while !writer.is_finished() {
        readers.push(
            fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&uptime),
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
        readers.truncate(64);
    }
    writer.join().unwrap();
    drop(readers);
    fs::remove_file(&uptime).unwrap();
    fs::write(&uptime, "100.00 400.00\n").unwrap();
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1p3".into())),
        "premise: after the handoffs the newest partition alone is found"
    );
    assert!(
        matches!(
            bound,
            Err(BindError::Identity(IdentityError::Unverifiable(
                "partitions"
            )))
        ),
        "a volume in use at every instant of the bind was bound: {bound:?}, driver {:?}",
        observed(&fixture, BDF)
    );
}

/// Release unbinds only a guarded device from `vfio-pci`, and a device on
/// any third driver gets no write. Here another actor moves the
/// guarded ENI onto a third driver after `restore` read it on `vfio-pci`
/// and before its unbind write, which reaches the device's driver at the
/// time of the write. Release must leave the device on the third driver and
/// keep the record. The sibling moves it there and back at the same point,
/// and release restores it.
#[test]
fn release_does_not_unbind_a_guarded_device_moved_onto_a_third_driver_before_its_unbind() {
    assert_eq!(ENI_BDF, "0000:00:06.0");
    let release_with = |back: bool| {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        bind_eni(&binder, Some(VOLUME), &FakeMetadata::new()).unwrap();
        let host = fixture.host.clone();
        binder.kernel.before_write.replace(Some((
            "/unbind=0000:00:06.0",
            Box::new(move || {
                rebind(&host, ENI_BDF, "pci-stub");
                if back {
                    rebind(&host, ENI_BDF, "vfio-pci");
                }
            }),
        )));
        let released = binder.release(&[]);
        let driver = observed(&fixture, ENI_BDF).0;
        let kept = mappings_path(&fixture.state_dir()).exists();
        (released, driver, kept)
    };
    let (released, driver, kept) = release_with(true);
    assert!(released.is_ok(), "{released:?}");
    assert_eq!((driver.as_deref(), kept), (Some("ena"), false));
    let (released, driver, kept) = release_with(false);
    assert!(released.is_err(), "{released:?}");
    assert_eq!(
        (driver.as_deref(), kept),
        (Some("pci-stub"), true),
        "the device another actor bound to a third driver stays there"
    );
}

/// A bind writes the unbind file of the kernel driver its second check
/// confirmed, and its rollback that of `vfio-pci`, so a device that sits
/// on a third driver when either write arrives gets no unbind. Here
/// another actor moves the controller
/// onto a third driver after the second check and before the bind's unbind
/// write. The bind fails at that write, its rollback refuses the device,
/// and the device stays on the third driver with the record kept.
#[test]
fn bind_does_not_unbind_a_device_moved_onto_a_third_driver_before_its_unbind() {
    assert_eq!(BDF, "0000:00:1f.0");
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let host = fixture.host.clone();
    binder.kernel.before_write.replace(Some((
        "/unbind=0000:00:1f.0",
        Box::new(move || rebind(&host, BDF, "pci-stub")),
    )));
    let bound = bind_volume(&binder, VOLUME, ALLOWLISTED);
    let Err(BindError::Unrestored(causes)) = bound else {
        panic!("a bind that cannot restore the device is unrestored: {bound:?}");
    };
    assert!(
        matches!(
            *causes,
            (BindError::Step { step: "unbind", .. }, BindError::Changed)
        ),
        "{causes:?}"
    );
    assert_eq!(
        observed(&fixture, BDF),
        (Some("pci-stub".into()), Some("pci-stub".into())),
        "the device another actor bound to a third driver stays there"
    );
    assert!(
        mappings_path(&fixture.state_dir()).exists(),
        "an unrestored bind keeps its record"
    );

    // Moved before the bind's override write, the device carries the
    // override the bind wrote over the other actor's. The rollback takes
    // that override back and leaves the device on the third driver.
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let host = fixture.host.clone();
    binder.kernel.before_write.replace(Some((
        "0000:00:1f.0/driver_override",
        Box::new(move || rebind(&host, BDF, "pci-stub")),
    )));
    let bound = bind_volume(&binder, VOLUME, ALLOWLISTED);
    assert!(matches!(bound, Err(BindError::Unrestored(_))), "{bound:?}");
    assert_eq!(
        observed(&fixture, BDF),
        (Some("pci-stub".into()), None),
        "the override the bind wrote stayed on a device it did not move"
    );
}

/// A failed bind's rollback refuses a device whose driver it cannot read as
/// it refuses one on a third driver it can name: it writes the recorded
/// override back over the `vfio-pci` override the bind wrote, and nothing
/// else. Here another actor puts the controller on a driver whose name is
/// outside UTF-8 before the bind's override write. The kernel refuses the
/// bind's unbind, and the rollback's first read cannot name the driver.
#[test]
fn bind_takes_its_override_back_from_a_device_whose_driver_its_rollback_cannot_read() {
    use std::os::unix::ffi::OsStrExt;
    assert_eq!(BDF, "0000:00:1f.0");
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    assert_eq!(
        observed(&fixture, BDF),
        (Some("nvme".into()), None),
        "premise: the controller starts on its kernel driver with no override"
    );
    let link = fixture.host.pci(BDF).join("driver");
    let third = fixture
        .host
        .sys
        .join("bus/pci/drivers")
        .join(std::ffi::OsStr::from_bytes(b"stub\xff"));
    let (from, to) = (link.clone(), third.clone());
    binder.kernel.before_write.replace(Some((
        "0000:00:1f.0/driver_override",
        Box::new(move || {
            fs::create_dir_all(&to).unwrap();
            fs::remove_file(&from).unwrap();
            symlink(&to, &from).unwrap();
        }),
    )));
    let bound = bind_volume(&binder, VOLUME, ALLOWLISTED);
    let Err(BindError::Unrestored(causes)) = bound else {
        panic!("a bind that cannot restore the device is unrestored: {bound:?}");
    };
    assert!(
        matches!(
            *causes,
            (BindError::Step { step: "unbind", .. }, BindError::Changed)
        ),
        "{causes:?}"
    );
    assert_eq!(
        (fs::read_link(&link).unwrap(), fixture.host.driver_link(BDF)),
        (third, None),
        "the device stays on the driver the rollback cannot read"
    );
    assert_eq!(
        fixture.host.driver_override(BDF),
        Some(None),
        "the override the bind wrote stayed on a device it did not move"
    );
    let writes = binder.kernel.writes.borrow();
    let unbind = writes
        .iter()
        .position(|(path, _)| path.ends_with("nvme/unbind"))
        .expect("premise: the bind wrote its unbind");
    assert_eq!(
        writes[unbind + 1..],
        [(
            format!("bus/pci/devices/{BDF}/driver_override"),
            "\n".to_owned()
        )],
        "the rollback writes the recorded override and nothing else"
    );
    assert!(
        mappings_path(&fixture.state_dir()).exists(),
        "an unrestored bind keeps its record"
    );
}

/// Moves `bdf` onto `driver` as another actor would, through a kernel of its
/// own: an unbind from its current driver, an override naming `driver`, and
/// a bind.
fn rebind(host: &Host, bdf: &str, driver: &str) {
    let probe = FakeKernel::new(host);
    fs::create_dir_all(host.sys.join("bus/pci/drivers").join(driver)).unwrap();
    if host.driver(bdf).is_some() {
        probe
            .write(&host.pci(bdf).join("driver/unbind"), bdf)
            .unwrap();
    }
    probe
        .write(&host.pci(bdf).join("driver_override"), driver)
        .unwrap();
    probe.write(&host.bind_file(driver), bdf).unwrap();
}

/// A private root and a shared directory, mode `0o777`, that the root
/// reaches through the link `n1`, for a detour that steps out of the root
/// after a missing level. Both sit in a fresh directory below the home
/// directory, since the preparation refuses a shared temporary directory
/// above them. The fresh directory has mode `0o700`, which no umask widens,
/// so the shared directory is the one level the preparation refuses.
fn detour_tree(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let base = std::env::var_os("HOME")
        .map_or_else(
            || std::env::current_dir().unwrap(),
            std::path::PathBuf::from,
        )
        .join(".tmp/kestrike-binder-tests");
    // SAFETY: reads the effective user ID.
    prepare_state_dir(&base, unsafe { libc::geteuid() }).unwrap();
    let scratch = fs::canonicalize(crate::scratch::own_dir(&base, tag, 0o700)).unwrap();
    let shared = scratch.join("shared");
    fs::create_dir(&shared).unwrap();
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).unwrap();
    let root = scratch.join("root");
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    symlink(&shared, root.join("n1")).unwrap();
    (root, shared)
}

/// `root/new/../n1/new/deeper`, whose nearest existing ancestor is the
/// private root, leads its creation through the link into
/// the shared directory. The preparation refuses the shared directory before
/// it creates anything in it, as it does for the plain `root/n1/new/deeper`.
#[test]
fn a_detour_into_a_shared_directory_refuses_before_creating_there() {
    // SAFETY: reads the effective user ID.
    let own = unsafe { libc::geteuid() };
    let (root, shared) = detour_tree("detour");
    for spelling in ["n1/new/deeper", "new/../n1/new/deeper"] {
        let path = std::path::PathBuf::from(format!("{}/{spelling}", root.display()));
        let refused = prepare_state_dir(&path, own).unwrap_err();
        assert_eq!(
            refused.kind(),
            io::ErrorKind::PermissionDenied,
            "{spelling}"
        );
        assert!(
            refused.to_string().contains("shared"),
            "{spelling}: {refused}"
        );
        assert!(
            !shared.join("new").exists(),
            "{spelling}: created inside the shared directory before refusing it"
        );
    }
    fs::remove_dir_all(root.parent().unwrap()).unwrap();
}

/// A link any user may place at `shared/new` would steer a detour's next
/// level into a directory of that user's choosing; the
/// preparation refuses before it reaches the link.
#[test]
fn a_link_in_a_shared_directory_cannot_steer_a_detours_creation() {
    use std::os::unix::fs::DirBuilderExt;
    // SAFETY: reads the effective user ID.
    let own = unsafe { libc::geteuid() };
    let (root, shared) = detour_tree("steer");
    let chosen = root.parent().unwrap().join("chosen");
    fs::DirBuilder::new().mode(0o700).create(&chosen).unwrap();
    symlink(&chosen, shared.join("new")).unwrap();
    let path = std::path::PathBuf::from(format!("{}/new/../n1/new/deeper", root.display()));
    let outcome = prepare_state_dir(&path, own);
    assert!(
        !chosen.join("deeper").exists(),
        "created {} through the shared directory's link, then returned {outcome:?}",
        chosen.join("deeper").display()
    );
    let refused = outcome.unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied, "{refused}");
    assert!(refused.to_string().contains("shared"), "{refused}");
    fs::remove_dir_all(root.parent().unwrap()).unwrap();
}

/// Under umask `0o002` the fresh directory [`detour_tree`] makes keeps its
/// group and other write bits clear, so the private root and every level
/// above it pass the check and a refusal below the root names the shared
/// directory.
#[test]
fn a_detour_tree_made_under_a_group_writable_umask_keeps_its_root_private() {
    crate::exact_child::run(
        "bind::binder_tests::a_detour_tree_made_under_a_group_writable_umask_keeps_its_root_private",
        std::time::Duration::from_secs(60),
        || {
            // SAFETY: `umask` reads no memory, and the child runs this one test, so no other sees the changed mask.
            unsafe { libc::umask(0o002) };
            let (root, _) = detour_tree("umask");
            // SAFETY: reads the effective user ID.
            let private = private_state_dir(&root, unsafe { libc::geteuid() });
            fs::remove_dir_all(root.parent().unwrap()).unwrap();
            assert_eq!(private, Ok(()), "a level at or above the root is shared");
        },
    );
}

/// `answer_reads` replaces the file at `path` with a FIFO that holds `first` and has a writer, so the first read's
/// open returns at once.
fn answer_reads(path: &std::path::Path, first: &'static [u8]) -> std::thread::JoinHandle<()> {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    let (path, later) = (path.to_owned(), path.with_extension("later"));
    fs::rename(&path, &later).unwrap();
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated path; the call keeps no pointer.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let mut pipe = fs::File::options()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    pipe.write_all(first).unwrap();
    std::thread::spawn(move || {
        let mut unread: libc::c_int = 1;
        while unread > 0 {
            assert!(later.exists(), "no read took {first:?} from the pipe");
            std::thread::sleep(std::time::Duration::from_millis(1));
            // SAFETY: `FIONREAD` stores the pipe's unread byte count in `unread`.
            let read = unsafe { libc::ioctl(pipe.as_raw_fd(), libc::FIONREAD, &mut unread) };
            assert_eq!(read, 0, "{}", io::Error::last_os_error());
        }
        fs::rename(&later, &path).unwrap();
    })
}

/// [`start_one_test_polled`] sets the environment variable named by `RELEASE_BASE` to the child's scratch base.
const RELEASE_BASE: &str = "KESTRIKE_RELEASE_CASE_BASE";

/// [`start_one_test_polled`] sets the environment variable named by `RELEASE_ROLE` to the child's test ID.
const RELEASE_ROLE: &str = "KESTRIKE_RELEASE_CASE_ROLE";

/// [`REAP`] bounds how long [`one_test_child`] waits for the child's exit status after calling `kill`, even if
/// `kill` returns an error.
const REAP: std::time::Duration = std::time::Duration::from_secs(10);

const WAIT_POLL: std::time::Duration = std::time::Duration::from_millis(10);

/// `Ok(None)` means a poll that began behind a clock reading at or past `until` reported `child` running. The
/// reading precedes the poll, so a thread held between two steps of the loop still makes that last poll before the
/// wait returns `Ok(None)`, and the wait returns any status its last poll reports, `until` reached or not.
/// Where the reading behind a poll finds `until` reached, the wait polls again without sleeping.
fn wait_until(
    child: &mut std::process::Child,
    poll: &mut impl FnMut(&mut std::process::Child) -> io::Result<Option<std::process::ExitStatus>>,
    until: std::time::Instant,
) -> io::Result<Option<std::process::ExitStatus>> {
    loop {
        let spent = std::time::Instant::now() >= until;
        let ended = poll(child)?;
        if ended.is_some() || spent {
            return Ok(ended);
        }
        if std::time::Instant::now() < until {
            std::thread::sleep(WAIT_POLL);
        }
    }
}

/// Runs test `id` alone in a child of this executable, with `base` in [`RELEASE_BASE`] and the child's output in
/// files under `base`. If the wait up to `deadline` returns `Ok(None)`, [`one_test_child`] calls `kill`
/// on `child` and waits up to [`REAP`] for its exit status. `Ok` means the child exited
/// with success after one test that entered the case and passed.
///
/// # Panics
///
/// Only `Ok(None)` from the initial wait triggers `child.kill()`. On an initial wait error, the parent panics
/// immediately and preserves `base`. The parent also panics and preserves `base` if the wait after `kill` returns
/// an error or reaches its [`REAP`] deadline with the child still running.
fn one_test_child(id: &str, base: &Path, deadline: std::time::Duration) -> Result<(), String> {
    one_test_child_polled(id, base, deadline, std::process::Child::try_wait, REAP)
}

fn one_test_child_polled(
    id: &str,
    base: &Path,
    deadline: std::time::Duration,
    poll: impl FnMut(&mut std::process::Child) -> io::Result<Option<std::process::ExitStatus>>,
    reap: std::time::Duration,
) -> Result<(), String> {
    let started = start_one_test_polled(id, base, base, deadline, poll, reap)?;
    if started.credited(id) {
        return Ok(());
    }
    Err(started.text())
}

struct Started {
    ended: Result<std::process::ExitStatus, String>,
    stdout: String,
    stderr: String,
}

impl Started {
    fn passed_one_test(&self) -> bool {
        let summary = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; ";
        matches!(&self.ended, Ok(status) if status.success())
            && self.stdout.lines().any(|line| line == "running 1 test")
            && self.stdout.lines().any(|line| line.starts_with(summary))
    }

    fn entered_by_its_base(&self, id: &str) -> bool {
        let entered = format!("entered {id}");
        self.stdout.lines().any(|line| line.ends_with(&entered))
    }

    fn credited(&self, id: &str) -> bool {
        self.passed_one_test() && self.entered_by_its_base(id)
    }

    fn text(&self) -> String {
        let end = (self.ended.as_ref()).map_or_else(Clone::clone, ToString::to_string);
        format!("{end}\nstdout:\n{}\nstderr:\n{}", self.stdout, self.stderr)
    }
}

fn start_one_test_polled(
    id: &str,
    base: &Path,
    outputs: &Path,
    deadline: std::time::Duration,
    mut poll: impl FnMut(&mut std::process::Child) -> io::Result<Option<std::process::ExitStatus>>,
    reap: std::time::Duration,
) -> Result<Started, String> {
    use std::time::Instant;
    let output = |name: &str| {
        fs::File::create_new(outputs.join(name)).map_err(|error| format!("create {name}: {error}"))
    };
    let exe = std::env::current_exe().map_err(|error| format!("the test executable: {error}"))?;
    let mut command = std::process::Command::new(exe);
    command
        .args(["--exact", id, "--test-threads=1", "--nocapture"])
        .env(RELEASE_BASE, base)
        .env(RELEASE_ROLE, id)
        .stdin(std::process::Stdio::null())
        .stdout(output("stdout")?)
        .stderr(output("stderr")?);
    let quiet = super::fixture::spawn_quiet();
    let spawned = command.spawn();
    drop(quiet);
    let mut child = spawned.map_err(|error| format!("spawn: {error}"))?;
    let ended = match wait_until(&mut child, &mut poll, Instant::now() + deadline) {
        Ok(Some(status)) => Ok(status),
        Ok(None) => {
            let killed = child.kill();
            match wait_until(&mut child, &mut poll, Instant::now() + reap) {
                Ok(Some(_)) => Err(format!(
                    "stalled: killed at its deadline of {deadline:?} and reaped"
                )),
                unreaped => panic!(
                    "{id}: child {} is not reaped: after its kill ({killed:?}) the wait bounded by {reap:?} returned {unreaped:?}; the cleanup could not be completed and {} stays",
                    child.id(),
                    outputs.display()
                ),
            }
        }
        Err(error) => panic!(
            "{id}: the wait for child {} failed ({error}) and no signal was sent; the cleanup could not be completed and {} stays",
            child.id(),
            outputs.display()
        ),
    };
    let text = |name: &str| {
        fs::read_to_string(outputs.join(name)).unwrap_or_else(|error| format!("unread: {error}"))
    };
    Ok(Started {
        ended,
        stdout: text("stdout"),
        stderr: text("stderr"),
    })
}

fn in_a_child_with_its_base(id: &str, deadline: std::time::Duration, body: impl FnOnce(&Path)) {
    child_or_parent(id, "release-case", body, |base| {
        one_test_child(id, base, deadline)
    });
}

fn child_or_parent(
    id: &str,
    prefix: &str,
    child: impl FnOnce(&Path),
    parent: impl FnOnce(&Path) -> Result<(), String>,
) {
    if std::env::var_os(RELEASE_ROLE).is_some_and(|role| role == id) {
        let base = std::env::var_os(RELEASE_BASE)
            .unwrap_or_else(|| panic!("{id}: the child's role stands without {RELEASE_BASE}"));
        println!("entered {id}");
        return child(Path::new(&base));
    }
    assert_exited_children_wait();
    let base = crate::scratch::own_dir(&super::fixture::temp_base(), prefix, 0o700);
    let verdict = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| parent(&base)))
        .unwrap_or_else(|payload| {
            let kept = base.display();
            // `eprintln!` uses libtest's capture and can panic on a write error. The inner `catch_unwind`
            // preserves the parent's panic payload if reporting fails.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                eprintln!("{id}: the parent side panicked and {kept} stays");
            }));
            std::panic::resume_unwind(payload)
        });
    let removed = fs::remove_dir_all(&base);
    if let Err(failure) = verdict {
        panic!(
            "{id} in a child under {}, removed {removed:?}: {failure}",
            base.display()
        )
    }
    removed.unwrap_or_else(|error| panic!("{id}: remove {}: {error}", base.display()));
}

#[test]
fn child_or_parent_runs_the_parent_s_side_in_a_process_that_holds_a_base_without_its_own_role() {
    use std::ffi::OsStr;
    use std::time::{Duration, Instant};

    use crate::exact_child::{self, ExactChild};
    let id = "bind::binder_tests::child_or_parent_runs_the_parent_s_side_in_a_process_that_holds_a_base_without_its_own_role";
    if exact_child::is_child(id) {
        exact_child::report(&exact_child::entered(id));
        let mut ran = false;
        child_or_parent(
            id,
            "supervision-case",
            |base| panic!("{id}: the child side ran on {}", base.display()),
            |_| {
                ran = true;
                Ok(())
            },
        );
        assert!(ran, "the parent side ran");
        return;
    }
    let held = OsStr::new("/held-for-another-purpose");
    for role in [None, Some("bind::binder_tests::another_case")] {
        let base = (RELEASE_BASE, held);
        // The `None` case clears `RELEASE_ROLE` in the child regardless of its value in the parent.
        let spawned = match role {
            None => ExactChild::spawn_under("env", &["-u", RELEASE_ROLE], id, &[base]),
            Some(role) => ExactChild::spawn(id, &[base, (RELEASE_ROLE, OsStr::new(role))]),
        };
        let outcome = spawned
            .unwrap_or_else(|error| panic!("spawn {id}: {error}"))
            .finish(Instant::now() + Duration::from_secs(60));
        assert!(
            exact_child::credited(id, &outcome),
            "role {role:?}: {outcome:?}"
        );
    }
}

#[test]
fn child_or_parent_keeps_the_base_of_a_parent_side_that_panics() {
    let id = "bind::binder_tests::child_or_parent_keeps_the_base_of_a_parent_side_that_panics";
    let own = format!("{id}: the parent side's own panic");
    let mut seen = None;
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        child_or_parent(
            id,
            "supervision-case",
            |_| panic!("{id}: the child side ran in the parent"),
            |base| {
                seen = Some(base.to_path_buf());
                panic!("{own}")
            },
        );
    }));
    let base = seen.expect("the parent side ran");
    let kept = base.is_dir();
    let removed = fs::remove_dir_all(&base);
    assert_eq!(panic_text(caught), own);
    assert!(kept, "child_or_parent removed {}", base.display());
    removed.unwrap_or_else(|error| panic!("remove {}: {error}", base.display()));
}

#[test]
fn child_or_parent_removes_the_base_of_a_parent_side_that_returns() {
    let id = "bind::binder_tests::child_or_parent_removes_the_base_of_a_parent_side_that_returns";
    for verdict in [Ok(()), Err("the parent side's own failure".to_owned())] {
        let mut seen = None;
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            child_or_parent(
                id,
                "supervision-case",
                |_| panic!("{id}: the child side ran in the parent"),
                |base| {
                    seen = Some((base.to_path_buf(), base.is_dir()));
                    verdict.clone()
                },
            );
        }));
        let (base, made) = seen.expect("the parent side ran");
        assert!(
            made,
            "the parent side found no directory at {}",
            base.display()
        );
        let left = fs::symlink_metadata(&base).map(|meta| meta.file_type());
        assert!(
            matches!(&left, Err(error) if error.kind() == io::ErrorKind::NotFound),
            "{verdict:?}: child_or_parent left {}: {left:?}",
            base.display()
        );
        match verdict {
            Ok(()) => assert!(caught.is_ok(), "child_or_parent {}", outcome_text(&caught)),
            Err(failure) => {
                assert!(
                    caught.is_err(),
                    "child_or_parent returned behind the parent side's failure: {failure}"
                );
                assert_eq!(
                    panic_text(caught),
                    format!(
                        "{id} in a child under {}, removed Ok(()): {failure}",
                        base.display()
                    )
                );
            }
        }
    }
}

#[test]
fn child_or_parent_refuses_a_process_whose_exited_children_do_not_wait() {
    let id =
        "bind::binder_tests::child_or_parent_refuses_a_process_whose_exited_children_do_not_wait";
    crate::exact_child::run(id, std::time::Duration::from_secs(60), || {
        for (handler, flags) in [(libc::SIG_IGN, 0), (libc::SIG_DFL, libc::SA_NOCLDWAIT)] {
            // SAFETY: all-zero bytes are a valid `sigaction`, and `action` is one initialized record. The changed
            // disposition stays inside this one-case child, which starts no child of its own.
            let set = unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = handler;
                action.sa_flags = flags;
                libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut())
            };
            assert_eq!(set, 0, "{}", io::Error::last_os_error());
            let mut ran = false;
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                child_or_parent(
                    id,
                    "supervision-case",
                    |_| panic!("{id}: the child side ran in the parent"),
                    |_| {
                        ran = true;
                        Ok(())
                    },
                );
            }));
            let (ignored, unwaited) = (handler == libc::SIG_IGN, flags != 0);
            assert!(
                !ran,
                "child_or_parent ran its parent side where SIGCHLD reads ignored {ignored}, SA_NOCLDWAIT {unwaited}"
            );
            assert_eq!(
                panic_text(caught),
                format!(
                    "premise: an exited child stays until this process waits; SIGCHLD reads ignored {ignored}, SA_NOCLDWAIT {unwaited}"
                )
            );
        }
    });
}

#[test]
fn a_stale_scratch_base_in_the_environment_leaves_the_teardown_case_to_run_in_its_child() {
    use super::replay_control::{TEARDOWN_BODY, TEARDOWN_CASE};
    let outputs = crate::scratch::own_dir(&super::fixture::temp_base(), "stale-base-case", 0o700);
    let stale = outputs.join("absent-base");
    let absent = matches!(fs::symlink_metadata(&stale), Err(ref error) if error.kind() == io::ErrorKind::NotFound);
    let started = start_one_test_polled(
        TEARDOWN_CASE,
        &stale,
        &outputs,
        std::time::Duration::from_secs(120),
        std::process::Child::try_wait,
        REAP,
    );
    let still_absent = matches!(fs::symlink_metadata(&stale), Err(ref error) if error.kind() == io::ErrorKind::NotFound);
    let removed = fs::remove_dir_all(&outputs);
    let started = started.unwrap_or_else(|error| panic!("{TEARDOWN_CASE}: {error}"));
    let entry = format!("entered {TEARDOWN_CASE}");
    let own_lines = |holds: &dyn Fn(&str) -> bool| started.stdout.lines().any(holds);
    let observed = (
        absent && still_absent,
        started.passed_one_test(),
        started.credited(TEARDOWN_CASE),
        own_lines(&|line| line.ends_with(&entry) && !line.ends_with(&format!(": {entry}"))),
        own_lines(&|line| line.ends_with(&format!(": {entry}"))),
        own_lines(&|line| line.contains(TEARDOWN_BODY)),
    );
    assert_eq!(
        observed,
        (true, true, false, false, false, false),
        "(the exported scratch base names no entry, the started run passed one test, the supervisor's credit of that run, its own output holds an unprefixed entry line, a prefixed entry line, the body's line): the run's pass rests on its exact child, whose output goes to the pipe its supervisor reads, so the started process's own output holds none of the three lines and the credit one_test_child gives refuses the pass; removed {removed:?}\n{}",
        started.text()
    );
    removed.unwrap_or_else(|error| panic!("remove {}: {error}", outputs.display()));
}

#[test]
fn a_supervised_run_that_exits_with_failure_earns_no_credit_whatever_its_output() {
    use std::os::unix::process::ExitStatusExt;
    let id = "bind::binder_tests::a_supervised_case";
    let started = |raw: i32| Started {
        ended: Ok(std::process::ExitStatus::from_raw(raw)),
        stdout: format!(
            "running 1 test\nentered {id}\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n"
        ),
        stderr: String::new(),
    };
    assert_eq!(
        [0, 1 << 8, libc::SIGKILL].map(|raw| started(raw).credited(id)),
        [true, false, false],
        "(exit 0, exit 1, killed by SIGKILL), each with the same passing output and entry line: the credit needs a successful exit"
    );
}

#[test]
fn a_supervised_run_earns_no_credit_without_one_passed_test_that_its_own_case_entered() {
    use std::os::unix::process::ExitStatusExt;
    let id = "bind::binder_tests::a_supervised_case";
    let ok = |tests: usize| {
        format!(
            "test result: ok. {tests} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s"
        )
    };
    let failed = "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s";
    let rows = [
        (
            "one passed test that the case entered",
            format!("running 1 test\nentered {id}\n{}\n", ok(1)),
        ),
        ("no entry line", format!("running 1 test\n{}\n", ok(1))),
        (
            "the entry line of another case",
            format!("running 1 test\nentered {id}_other\n{}\n", ok(1)),
        ),
        (
            "no test ran",
            format!("running 0 tests\nentered {id}\n{}\n", ok(0)),
        ),
        (
            "two tests ran",
            format!("running 2 tests\nentered {id}\n{}\n", ok(2)),
        ),
        (
            "a failed summary",
            format!("running 1 test\nentered {id}\n{failed}\n"),
        ),
    ];
    let credited = rows.map(|(row, stdout)| {
        let started = Started {
            ended: Ok(std::process::ExitStatus::from_raw(0)),
            stdout,
            stderr: String::new(),
        };
        (row, started.credited(id))
    });
    assert_eq!(
        credited,
        [
            ("one passed test that the case entered", true),
            ("no entry line", false),
            ("the entry line of another case", false),
            ("no test ran", false),
            ("two tests ran", false),
            ("a failed summary", false),
        ],
        "(output of a run that exited 0, credit): the credit needs the summary of one passed test and the entry line of the supervised case"
    );
}

/// [`one_test_child`] returns `Err` for a child that enters and exits with failure, for a run of another case
/// that passes one test, and for a child killed at its deadline. `Ok` requires the supervised case's entry line
/// beside the summary of one passed test.
#[test]
fn one_test_child_credits_no_child_that_fails_passes_another_case_or_stalls() {
    use std::os::unix::fs::DirBuilderExt;
    let id = "bind::binder_tests::one_test_child_credits_no_child_that_fails_passes_another_case_or_stalls";
    let other = "bind::binder_tests::a_supervised_run_that_exits_with_failure_earns_no_credit_whatever_its_output";
    let child = |base: &Path| match base.file_name().and_then(std::ffi::OsStr::to_str) {
        Some("stalls") => sleep_past_the_deadline(base),
        row => panic!("{id}: the child side under {row:?} fails"),
    };
    supervision_case(id, child, |base| {
        let minute = std::time::Duration::from_secs(60);
        let rows = [
            ("fails", id, minute),
            ("passes another case", other, minute),
            ("stalls", id, STALL),
        ];
        let seen = rows.map(|(row, case, deadline)| {
            let own = base.join(row);
            fs::DirBuilder::new().mode(0o700).create(&own).unwrap();
            let text = match one_test_child(case, &own, deadline) {
                Ok(()) => "Ok".to_owned(),
                Err(failure) => failure,
            };
            let entry = format!("entered {case}");
            let entered = text.lines().any(|line| line.ends_with(&entry));
            let one_passed = (text.lines())
                .any(|line| line.starts_with("test result: ok. 1 passed; 0 failed; "));
            (
                row,
                text.lines().next().unwrap_or_default().to_owned(),
                (row != "stalls").then_some(entered),
                one_passed,
            )
        });
        assert_eq!(
            seen,
            [
                ("fails", "exit status: 101".to_owned(), Some(true), false),
                (
                    "passes another case",
                    "exit status: 0".to_owned(),
                    Some(false),
                    true
                ),
                (
                    "stalls",
                    format!("stalled: killed at its deadline of {STALL:?} and reaped"),
                    None,
                    false
                ),
            ],
            "(child, first line of the failure one_test_child returns, the case's entry line in its output, the summary of one passed test in it): no row returns Ok"
        );
    });
}

#[test]
fn release_does_not_verify_an_override_it_could_not_read() {
    let id = "bind::binder_tests::release_does_not_verify_an_override_it_could_not_read";
    in_a_child_with_its_base(id, std::time::Duration::from_secs(60), |base| {
        for first in [&b"\xff\n"[..], &b"vfio-pci\n"[..]] {
            let fixture = Fixture::under(base, 4096);
            let binder = new_binder(&fixture);
            bind_eni(&binder, None, &FakeMetadata::new()).unwrap();
            let override_file = fixture.host.pci(ENI_BDF).join("driver_override");
            let (started, feeder) = std::sync::mpsc::channel();
            binder.kernel.after_write.replace(Some((
                "0000:00:06.0/driver_override=\n",
                Box::new(move || started.send(answer_reads(&override_file, first)).unwrap()),
            )));
            let refused = binder.release(&[]);
            assert!(
                matches!(
                    refused,
                    Err(BindError::Step {
                        step: "restore",
                        error: None,
                        ..
                    })
                ),
                "{first:?}: {refused:?}"
            );
            assert!(mappings_path(&fixture.state_dir()).exists(), "{first:?}");
            drop((binder, fixture));
            let feeder = feeder.recv().unwrap();
            let bound = std::time::Duration::from_secs(10);
            let until = std::time::Instant::now() + bound;
            while !feeder.is_finished() {
                assert!(
                    std::time::Instant::now() < until || feeder.is_finished(),
                    "{first:?}: the feeder's thread has not ended {bound:?} behind the first read"
                );
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            feeder.join().unwrap();
        }
    });
}

/// The child's 60 s sleep exceeds the 200 ms stall deadline.
const STALL: std::time::Duration = std::time::Duration::from_millis(200);

const UNREAPED_CASE_REAP: std::time::Duration = std::time::Duration::from_millis(100);

const LEFT_CHILD_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

const LEFT_CHILD_POLL: std::time::Duration = std::time::Duration::from_millis(10);

/// The unreaped case runs in the test process, so its poll assertion enforces the same 60-second hang limit as the
/// harness.
const HANG_GUARD: std::time::Duration = std::time::Duration::from_secs(60);

fn supervision_case(id: &str, child: impl FnOnce(&Path), parent: impl FnOnce(&Path)) {
    let parent = |base: &Path| {
        parent(base);
        Ok(())
    };
    child_or_parent(id, "supervision-case", child, parent);
}

fn sleep_past_the_deadline(_: &Path) {
    std::thread::sleep(std::time::Duration::from_secs(60));
}

/// The failed-wait case's child returns once its parent has made `released` under `base`, so a kill the supervision
/// sent on its failed wait would reach a running child.
fn return_once_released(base: &Path) {
    let until = std::time::Instant::now() + LEFT_CHILD_WAIT;
    loop {
        // The clock reading precedes the look for `released`, so a release made ahead of the deadline is found
        // before a late reading can fail the child.
        let late = std::time::Instant::now() >= until;
        if base.join("released").exists() {
            return;
        }
        assert!(
            !late,
            "the parent made no release within {LEFT_CHILD_WAIT:?}"
        );
        std::thread::sleep(LEFT_CHILD_POLL);
    }
}

fn outcome_text<T: std::fmt::Debug>(caught: &std::thread::Result<T>) -> String {
    match caught {
        Ok(returned) => format!("returned {returned:?}"),
        Err(payload) => payload.downcast_ref::<String>().map_or_else(
            || "panicked with no text".to_owned(),
            |text| format!("panicked: {text}"),
        ),
    }
}

fn panic_text<T: std::fmt::Debug>(caught: std::thread::Result<T>) -> String {
    match caught {
        Ok(returned) => panic!("the supervision returned {returned:?}"),
        Err(payload) => match payload.downcast::<String>() {
            Ok(text) => *text,
            Err(_) => panic!("the supervision panicked with no text"),
        },
    }
}

/// `pid` names an unreaped child of this process that no other code waits for.
fn reap_left(pid: u32) -> std::process::ExitStatus {
    use std::os::unix::process::ExitStatusExt;
    let pid = libc::pid_t::try_from(pid).expect("a process ID fits pid_t");
    let mut status = 0;
    let mut poll = |until: std::time::Instant| loop {
        // The clock reading precedes the wait, so a child that ended ahead of `until` is reaped before a late
        // reading can end the poll. `None` means a wait that began at or past `until` found the child running.
        let late = std::time::Instant::now() >= until;
        // SAFETY: `status` is writable for one `int`.
        let found = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        if found == pid {
            return Some(std::process::ExitStatus::from_raw(status));
        }
        assert_eq!(found, 0, "wait for {pid}: {}", io::Error::last_os_error());
        if late {
            return None;
        }
        std::thread::sleep(LEFT_CHILD_POLL);
    };
    if let Some(ended) = poll(std::time::Instant::now() + LEFT_CHILD_WAIT) {
        return ended;
    }
    // SAFETY: `kill` reads no memory.
    let killed = unsafe { libc::kill(pid, libc::SIGKILL) };
    let reaped = poll(std::time::Instant::now() + REAP);
    panic!(
        "child {pid} did not end within {LEFT_CHILD_WAIT:?}: kill returned {killed}, then the wait read {reaped:?} within {REAP:?}"
    )
}

#[test]
fn the_release_case_supervision_returns_a_stall_behind_a_kill_and_a_reap() {
    use std::os::unix::process::ExitStatusExt;
    let id =
        "bind::binder_tests::the_release_case_supervision_returns_a_stall_behind_a_kill_and_a_reap";
    supervision_case(id, sleep_past_the_deadline, |base| {
        let mut polled = Vec::new();
        let poll = |child: &mut std::process::Child| {
            let status = child.try_wait();
            let read = status.as_ref().copied().map_err(io::Error::kind);
            polled.push((std::time::Instant::now(), read));
            status
        };
        // The spawn guard waits for `holder` to drop `live`. The child's `STALL` interval starts after that wait.
        let live = super::fixture::Live::enter();
        let called = std::time::Instant::now();
        let holder = std::thread::spawn(move || {
            std::thread::sleep(STALL * 2);
            let released = std::time::Instant::now();
            drop(live);
            released
        });
        let ended = one_test_child_polled(id, base, STALL, poll, REAP);
        let released = holder.join().unwrap();
        let failure = ended.expect_err("a stalled child passed");
        let stalled = format!("stalled: killed at its deadline of {STALL:?} and reaped");
        assert!(failure.starts_with(&stalled), "{failure}");
        assert!(base.is_dir(), "the supervision removed {}", base.display());
        let reads: Vec<_> = polled.iter().map(|(_, read)| *read).collect();
        let last = reads.last().copied();
        assert!(
            matches!(last, Some(Ok(Some(status))) if status.signal() == Some(libc::SIGKILL)),
            "{reads:?}"
        );
        let first = polled.first().map(|(at, _)| *at).unwrap();
        let held = first.duration_since(called);
        assert!(
            held >= STALL,
            "premise: the spawn waits for the case's membership; the first poll came {held:?} after the call"
        );
        let ended_at = polled.iter().find(|(_, read)| matches!(read, Ok(Some(_))));
        // `released` precedes the child spawn, which precedes the start of the `STALL` interval, so the
        // kill follows `released` by at least `STALL`. `REAP / 2` from the first poll guards against a hang.
        let ran = ended_at.map(|(at, _)| (at.duration_since(released), at.duration_since(first)));
        assert!(
            ran.is_some_and(
                |(from_release, from_first)| from_release >= STALL && from_first < REAP / 2
            ),
            "the child ended {ran:?} after the membership's release and after the first poll; required at least {STALL:?} after the release and under {:?} after the first poll: {reads:?}",
            REAP / 2
        );
    });
}

#[test]
fn the_release_case_supervision_panics_with_the_child_and_the_base_on_a_failed_first_wait() {
    let id = "bind::binder_tests::the_release_case_supervision_panics_with_the_child_and_the_base_on_a_failed_first_wait";
    supervision_case(id, return_once_released, |base| {
        let mut ids = Vec::new();
        let poll = |child: &mut std::process::Child| {
            ids.push(child.id());
            Err(io::Error::other("a scripted failed wait"))
        };
        let deadline = std::time::Duration::from_secs(60);
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            one_test_child_polled(id, base, deadline, poll, REAP)
        }));
        let Some(&pid) = ids.first() else {
            panic!(
                "the supervision polled no child; it {}",
                outcome_text(&caught)
            )
        };
        let entry = format!("entered {id}");
        let until = std::time::Instant::now() + LEFT_CHILD_WAIT / 2;
        let held = loop {
            // The clock reading precedes the read of `stdout`, so an entry line written ahead of `until` is read
            // before a late reading can end the wait.
            let late = std::time::Instant::now() >= until;
            let stdout = fs::read_to_string(base.join("stdout"))
                .unwrap_or_else(|error| format!("unread: {error}"));
            if late || stdout.lines().any(|line| line.ends_with(&entry)) {
                break stdout;
            }
            std::thread::sleep(LEFT_CHILD_POLL);
        };
        let released = fs::File::create_new(base.join("released"));
        let status = reap_left(pid);
        assert!(base.is_dir(), "the supervision removed {}", base.display());
        released.unwrap_or_else(|error| panic!("release child {pid}: {error}"));
        let text = panic_text(caught);
        assert_eq!(ids.len(), 1, "the supervision's polls: {text}");
        for part in [
            id.to_owned(),
            format!("child {pid} "),
            "a scripted failed wait".to_owned(),
            base.display().to_string(),
        ] {
            assert!(text.contains(&part), "{text:?} names {part:?}");
        }
        assert!(status.success(), "child {pid} ended with {status}");
        assert!(
            held.lines().any(|line| line.ends_with(&entry)),
            "child {pid} printed no entry line within {:?}, ahead of its release: {held}",
            LEFT_CHILD_WAIT / 2
        );
    });
}

#[test]
fn the_release_case_supervision_panics_with_the_child_and_the_base_on_a_child_unreaped_at_its_bound()
 {
    use std::os::unix::process::ExitStatusExt;
    let id = "bind::binder_tests::the_release_case_supervision_panics_with_the_child_and_the_base_on_a_child_unreaped_at_its_bound";
    supervision_case(id, sleep_past_the_deadline, |base| {
        let zero = std::time::Duration::ZERO;
        let held = "held-across-the-cutoff";
        let arms = [
            ("running", zero, false, "returned Ok(None);"),
            (
                "running-past-a-deadline",
                UNREAPED_CASE_REAP,
                false,
                "returned Ok(None);",
            ),
            (held, zero, false, "returned Ok(None);"),
            ("failing", zero, true, "a scripted failed wait"),
        ];
        for (arm, deadline, fails_from_second, unreaped) in arms {
            let base = crate::scratch::own_dir(base, arm, 0o700);
            let mut polls = Vec::new();
            let mut before_the_kill = None;
            let poll = |child: &mut std::process::Child| {
                let now = std::time::Instant::now();
                polls.push((child.id(), now));
                let since = now.duration_since(polls[0].1);
                assert!(
                    since < HANG_GUARD,
                    "{arm}: the supervision still polled {since:?} after its first poll"
                );
                if polls.len() == 1 {
                    // The first poll outlasts the deadline, so the first wait ends at this poll where the reading ahead
                    // of it had reached the deadline, as under a zero deadline, and at the next poll otherwise. The
                    // kill follows, and `before_the_kill` precedes the start of the reap interval.
                    // The extra `UNREAPED_CASE_REAP * 2` puts the kill behind a reap cutoff counted from the deadline.
                    std::thread::sleep(deadline + UNREAPED_CASE_REAP * 2);
                    before_the_kill = Some(std::time::Instant::now());
                }
                if arm == held && polls.len() == 2 {
                    // This poll is the first of the reap wait and outlasts the reap bound, so it returns at or past
                    // the cutoff. A wait that gives up on a poll's status once the reading behind that poll has
                    // reached the cutoff stops on this poll, and the arm rejects it where this poll's stamp lies
                    // short of the reap bound behind `before_the_kill`.
                    std::thread::sleep(UNREAPED_CASE_REAP);
                }
                if fails_from_second && polls.len() > 1 {
                    Err(io::Error::other("a scripted failed wait"))
                } else {
                    Ok(None)
                }
            };
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                one_test_child_polled(id, &base, deadline, poll, UNREAPED_CASE_REAP)
            }));
            let (Some(&(pid, _)), Some(before_the_kill)) = (polls.first(), before_the_kill) else {
                panic!(
                    "{arm}: the supervision polled no child; it {}",
                    outcome_text(&caught)
                )
            };
            let status = reap_left(pid);
            let text = panic_text(caught);
            for part in [
                id.to_owned(),
                format!("child {pid} "),
                format!("{UNREAPED_CASE_REAP:?}"),
                "(Ok(()))".to_owned(),
                unreaped.to_owned(),
                base.display().to_string(),
            ] {
                assert!(text.contains(&part), "{arm}: {text:?} names {part:?}");
            }
            let polled_for = polls
                .last()
                .map(|&(_, at)| at.duration_since(before_the_kill));
            // On a child its polls report running throughout, the supervision gives up only behind a poll that
            // began behind its clock reading at or past its cutoff. The cutoff lies the reap bound behind its
            // reading after the kill, and the kill follows `before_the_kill`, stamped inside the first poll behind
            // that poll's sleep, so a thread held at any point leaves the last poll's stamp at least the reap
            // bound behind that stamp.
            assert!(
                fails_from_second || polled_for.is_some_and(|polled| polled >= UNREAPED_CASE_REAP),
                "{arm}: the supervision made its last poll {polled_for:?} after the stamp behind its first poll's sleep; required at least {UNREAPED_CASE_REAP:?}"
            );
            // A poll of the reap wait behind a reading under the cutoff follows, after the first such poll, a sleep
            // of at least `WAIT_POLL`, and one poll follows the reading that ends the wait. The first wait takes one
            // poll under a zero deadline and at most two under any other, so the count holds on any host.
            let first_wait = if deadline.is_zero() { 1 } else { 2 };
            let most = first_wait
                + 1
                + usize::try_from(UNREAPED_CASE_REAP.as_nanos() / WAIT_POLL.as_nanos()).unwrap();
            assert!(
                polls.len() <= most,
                "{arm}: the supervision polled {} times; its reap bound allows at most {most}",
                polls.len()
            );
            assert!(
                base.is_dir(),
                "{arm}: the supervision removed {}",
                base.display()
            );
            assert_eq!(
                status.signal(),
                Some(libc::SIGKILL),
                "{arm}: child {pid} ended with {status}"
            );
        }
    });
}

/// Bind records the original driver and override, and release restores and verifies them. The kernel keeps
/// a `driver_override` byte for byte up to its first newline, so an override that begins or ends with a space names
/// no driver and the record's trimmed text would name another. Bind refuses such a controller before any write and
/// leaves the override's bytes and no record. The same override without the space binds, and release writes it back.
#[test]
fn bind_refuses_an_override_with_edge_whitespace_before_any_write() {
    let file = format!("sys/bus/pci/devices/{BDF}/driver_override");
    let beyond = format!("{}\n", "n".repeat(65_536));
    for text in [" nvme\n", "nvme \n", " \n", &beyond] {
        let shown = &text[..text.len().min(8)];
        let fixture = Fixture::new(4096);
        fixture.file(&file, text);
        let binder = new_binder(&fixture);
        let refused = bind_volume(&binder, VOLUME, ALLOWLISTED);
        assert!(
            matches!(
                refused,
                Err(BindError::Identity(IdentityError::Attribute(
                    "driver_override"
                )))
            ),
            "{shown:?}: {refused:?}"
        );
        assert!(untouched(&binder), "{shown:?}");
        assert!(!mappings_path(&fixture.state_dir()).exists(), "{shown:?}");
        let left = fs::read_to_string(fixture.root.join(&file)).unwrap();
        assert!(left == text, "{shown:?}: the override's bytes changed");
    }
    let fixture = Fixture::new(4096);
    fixture.file(&file, "nvme\n");
    let binder = new_binder(&fixture);
    let mappings = bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    assert_eq!(
        mappings.nvme.unwrap().original_override.as_deref(),
        Some("nvme")
    );
    binder.release(&[]).unwrap();
    assert_eq!(
        fs::read_to_string(fixture.root.join(&file)).unwrap(),
        "nvme\n"
    );
}

/// The links of a host with `d0` at index 2, a VLAN on it at index 4, and
/// `d1` at index 3 holding no name of the form `if<N>`.
fn listed_none() -> Vec<Link> {
    vec![
        Link::ether(1, "lo", "00:00:00:00:00:00"),
        Link::ether(2, "d0", "1a:11:dc:da:69:8c"),
        Link::ether(3, "d1", "1e:bb:98:b2:34:31"),
        Link::ether(4, "d0.5", "1a:11:dc:da:69:8c").on("d0"),
    ]
}

/// [`listed_none`] with `change` made to `d1`, the device at index 3.
fn listed_with(change: impl FnOnce(Link) -> Link) -> Vec<Link> {
    let mut links = listed_none();
    links[2] = change(links[2].clone());
    links
}

/// The refusal of a restore's first listing that shows `links`, for the
/// device at `index`, or `None` where it names that device.
fn refused_at(links: &[Link], index: u32) -> Option<listing::Refusal> {
    let printed = fake_links::json(links);
    let [devices] = listing::arrays(&printed).expect("premise: the listing is in the closed form");
    let read = match listing::links(&devices) {
        Ok(read) => read,
        Err(refusal) => return Some(refusal),
    };
    listing::device_at(&read, index).err()
}

/// The index word `if2` of `d0` counts as held only when another device
/// holds it as its name or an altname. With no holder, the case the batch
/// resolves by index, the check passes; the word as the device's own
/// altname and a VLAN on the device pass as well. A VLAN named by the word
/// holds it, whatever device it is stacked on. A text that is no listing
/// is refused whole.
#[test]
fn an_index_word_counts_as_held_only_by_another_devices_name_or_altname() {
    let held = Some(listing::Refusal::Held { index: 2, by: 3 });
    let named = listed_with(|_| Link::ether(3, "if2", "1e:bb:98:b2:34:31"));
    let altnamed = listed_with(|d1| d1.altname("x9").altname("if2"));
    let first = listed_with(|d1| d1.altname("if2").altname("x9"));
    let mut own = listed_none();
    own[1] = own[1].clone().altname("if2");
    let mut own_name = listed_none();
    own_name[1] = Link::ether(2, "if2", "1a:11:dc:da:69:8c");
    let mut stacked = listed_none();
    stacked[3] = Link::ether(4, "if2", "1a:11:dc:da:69:8c").on("d1");
    assert_eq!(
        [
            refused_at(&listed_none(), 2),
            refused_at(&named, 2),
            refused_at(&altnamed, 2),
            refused_at(&first, 2),
            refused_at(&own, 2),
            refused_at(&own_name, 2),
            refused_at(&stacked, 2),
        ],
        [
            None,
            held.clone(),
            held.clone(),
            held.clone(),
            None,
            None,
            Some(listing::Refusal::Held { index: 2, by: 4 }),
        ],
        "(no holder, d1 named if2, d1 with the altnames x9 and if2, d1 with the altnames if2 and \
         x9, d0 with its own altname if2, the device at 2 named if2, a VLAN named if2 on d1)"
    );
    assert!(matches!(
        listing::arrays::<1>("garbage\n"),
        Err(listing::Refusal::Form { at: 0, .. })
    ));
    // The words behind a newline in a link's alias are the alias's, and the altnames of the alias's
    // device are read all the same: here `d1` holds the alias `x`, a newline and `y`, and the altname
    // `if2`.
    let aliased = listed_with(|d1| d1.alias("x\ny").altname("if2"));
    assert_eq!(refused_at(&aliased, 2), held);
}

/// The index word counts only on a listing with one device at the index.
/// An empty listing, and one that lists no device there, show no device to
/// name, and two devices at one index are refused. An alias whose words
/// behind a newline spell a link line of the index is no second device,
/// and hides no altname of its own device: here `d1` holds the alias `x`,
/// a newline and `2: y`, and the altname `if2`.
#[test]
fn an_index_word_counts_only_on_a_listing_with_one_device_at_the_index() {
    let aliased = listed_with(|d1| d1.alias("x\n2: y").altname("if2"));
    let doubled = listed_with(|_| Link::ether(2, "d1", "1e:bb:98:b2:34:31"));
    // The words `altname if2` inside a link's alias name no altname, with a backslash ahead of them
    // or without one.
    let described = listed_with(|d1| d1.alias("backup altname if2"));
    let escaped = listed_with(|d1| d1.alias("backup\\ altname if2"));
    let plain = listed_with(|d1| d1.alias("x\n2: y"));
    assert_eq!(
        [
            refused_at(&listed_none(), 2),
            refused_at(&aliased, 2),
            refused_at(&[], 2),
            refused_at(&listed_none(), 9),
            refused_at(&doubled, 2),
            refused_at(&described, 2),
            refused_at(&escaped, 2),
            refused_at(&plain, 2),
        ],
        [
            None,
            Some(listing::Refusal::Held { index: 2, by: 3 }),
            Some(listing::Refusal::Absent(2)),
            Some(listing::Refusal::Absent(9)),
            Some(listing::Refusal::Twice(2)),
            None,
            None,
            None,
        ],
        "(the control, an alias that spells a line of the index on a device with the altname, an \
         empty listing, no device at the index, two devices at the index, an alias that holds the \
         words of an altname, the same behind a backslash, an alias that spells a line of the index)"
    );
}

/// A name of the listing is compared whole, whatever characters it holds:
/// the kernel admits a device name that holds U+2003, and a VLAN named
/// `if2` on a lower device named `d`, U+2003 and `0` holds the index word
/// of the device at index 2. The lower device's name is no name of the
/// VLAN, so a VLAN on a device named `if2` does not hold the word.
#[test]
fn an_index_word_counts_as_held_by_a_vlan_whose_lower_device_s_name_holds_other_whitespace() {
    let mut spaced = listed_none();
    spaced[3] = Link::ether(4, "if2", "1a:11:dc:da:69:8c").on("d\u{2003}0");
    let mut lower = listed_none();
    lower[3] = Link::ether(4, "v0", "1a:11:dc:da:69:8c").on("if2");
    assert_eq!(
        [
            refused_at(&listed_none(), 2),
            refused_at(&spaced, 2),
            refused_at(&spaced, 4),
            refused_at(&lower, 2),
        ],
        [
            None,
            Some(listing::Refusal::Held { index: 2, by: 4 }),
            None,
            None,
        ],
        "(the control, a VLAN named if2 on such a device, the VLAN's own index, a VLAN on a device \
         named if2)"
    );
}

/// The links of a host on which an alias, a group and an alternative name
/// read as a link type and a MAC: a dummy device at 3, a TUN device at 4
/// and an IP-in-IP tunnel at 5, each with the alias
/// `link/ether 0a:11:22:33:44:55`, a dummy device at 6 in the group
/// `link/uplink` with that alias, and a SIT tunnel at 7 with the
/// alternative name `link/ether`.
fn listed_aliased() -> Vec<Link> {
    let alias = "link/ether 0a:11:22:33:44:55";
    let typed = |index, name: &str, kind: &str, address: Option<&str>| Link {
        kind: kind.to_owned(),
        address: address.map(str::to_owned),
        ..Link::ether(index, name, "")
    };
    let grouped = Link {
        group: "link/uplink".to_owned(),
        ..Link::ether(6, "d1", "c2:20:cc:0b:d3:59")
    };
    vec![
        typed(1, "lo", "loopback", Some("00:00:00:00:00:00")),
        Link::ether(3, "d0", "06:b0:67:b3:41:07").alias(alias),
        typed(4, "tun0", "none", None).alias(alias),
        typed(5, "t0", "ipip", Some("10.0.0.1")).alias(alias),
        grouped.alias(alias),
        typed(7, "sit0", "sit", Some("0.0.0.0")).altname("link/ether"),
    ]
}

/// A link holds a MAC where its `link_type` reads `ether` and its `address`
/// spells the MAC. The alias, the group and the alternative names of a
/// link are members of their own and name neither, and a link with no
/// hardware address is refused for the missing member.
#[test]
fn a_link_holds_a_mac_only_as_an_ethernet_link_of_that_address() {
    const ALIASED: [u8; 6] = [0x0a, 0x11, 0x22, 0x33, 0x44, 0x55];
    const OWN: [u8; 6] = [0x06, 0xb0, 0x67, 0xb3, 0x41, 0x07];
    const GROUPED: [u8; 6] = [0xc2, 0x20, 0xcc, 0x0b, 0xd3, 0x59];
    let printed = fake_links::json(&listed_aliased());
    let [devices] = listing::arrays(&printed).expect("premise: the listing is in the closed form");
    let links = listing::links(&devices).expect("premise: each link reads");
    let holds = |index, mac| listing::device_at(&links, index)?.holds_mac(mac);
    let unaddressed = Err(listing::Refusal::Member("address"));
    assert_eq!(
        [
            holds(3, OWN),
            holds(3, ALIASED),
            holds(4, ALIASED),
            holds(5, ALIASED),
            holds(4, OWN),
            holds(1, [0; 6]),
            holds(6, GROUPED),
            holds(6, ALIASED),
            holds(7, ALIASED),
        ],
        [
            Ok(true),
            Ok(false),
            unaddressed.clone(),
            Ok(false),
            unaddressed,
            Ok(false),
            Ok(true),
            Ok(false),
            Ok(false)
        ],
        "whether the link at an index holds a MAC: the dummy's its own address and the alias's, the TUN \
         device's and the tunnel's the alias's, the TUN device's the dummy's address, the loopback's its \
         all-zero address, the dummy's in the group link/uplink its own address and the alias's, and the \
         SIT tunnel's the alias's"
    );
}

/// The VFIO no-IOMMU parameter is read at the fixed sysfs path
/// `module/vfio/parameters/enable_unsafe_noiommu_mode`, and a missing entry
/// is read as a kernel without the parameter, the unsafe mode off. A tmpfs
/// the mount table lists at `/sys/module/vfio/parameters` covers the entry
/// on a host with a guest IOMMU and the unsafe mode on, a contradictory
/// posture, so the parameter's value is unknown and neither posture is
/// established. Without the cover the bind refuses `Posture`.
#[test]
fn a_no_iommu_parameter_under_a_covered_parameter_directory_establishes_no_posture() {
    let bound = |cover: bool| {
        let fixture = Fixture::new(4096);
        fs::create_dir(fixture.host.sys.join("class/iommu/dmar0")).unwrap();
        fixture.file(
            "sys/module/vfio/parameters/enable_unsafe_noiommu_mode",
            "Y\n",
        );
        let mut mounts = String::from("/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n");
        if cover {
            let covered = fixture.root.join("sys/module/vfio/parameters");
            fs::remove_dir_all(&covered).unwrap();
            fs::create_dir_all(&covered).unwrap();
            mounts.push_str("tmpfs /sys/module/vfio/parameters tmpfs rw 0 0\n");
        }
        fixture.mounts(&mounts);
        let binder = new_binder(&fixture);
        let bound = bind_volume(&binder, VOLUME, ALLOWLISTED).map(drop);
        (bound, untouched(&binder))
    };
    assert!(
        matches!(bound(false), (Err(BindError::Posture), true)),
        "premise"
    );
    let (covered, untouched) = bound(true);
    assert!(
        matches!(covered, Err(BindError::Posture)) && untouched,
        "a covered no-IOMMU parameter read as the unsafe mode off: {covered:?}, untouched {untouched}"
    );
}

/// A mount of another type beside the VFIO parameter directory, here a tmpfs
/// at `/sys/module/other`, covers nothing the posture check reads, so a host
/// with a guest IOMMU and the unsafe mode off still binds.
#[test]
fn a_mount_beside_the_no_iommu_parameter_leaves_the_posture_established() {
    let fixture = Fixture::new(4096);
    fs::create_dir(fixture.host.sys.join("class/iommu/dmar0")).unwrap();
    fixture.file(
        "sys/module/vfio/parameters/enable_unsafe_noiommu_mode",
        "N\n",
    );
    fs::create_dir_all(fixture.root.join("sys/module/other")).unwrap();
    fixture.mounts("/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\ntmpfs /sys/module/other tmpfs rw 0 0\n",
    );
    let binder = new_binder(&fixture);
    let bound = bind_volume(&binder, VOLUME, ALLOWLISTED).map(drop);
    assert!(
        bound.is_ok() && !untouched(&binder),
        "a mount beside the parameter directory refused the bind: {bound:?}"
    );
}

/// Every driver write of a bind follows a record its reader admits, from
/// which a release restores the device. The controller sits at a PCI
/// address whose domain takes five hexadecimal digits, the form sysfs
/// prints for a domain above `ffff` and the record's reader refuses. The
/// bind either refuses with no driver write, no record and the controller
/// on `nvme`, or leaves a record that reads back and that a release
/// restores from.
#[test]
fn a_bind_moves_a_device_only_under_a_record_its_reader_admits() {
    const WIDE: &str = "10000:00:1e.0";
    let fixture = Fixture::new(4096);
    fixture.controller("nvme2", WIDE, "vol0fedcba9876543210", 4096);
    let binder = new_binder(&fixture);
    let bound = bind_volume(&binder, "vol0fedcba9876543210", ALLOWLISTED);
    if untouched(&binder) {
        assert!(bound.is_err(), "a bind that moves nothing refuses");
        assert_eq!(observed(&fixture, WIDE), (Some("nvme".into()), None));
        assert!(
            !mappings_path(&fixture.state_dir()).exists(),
            "a bind that moves nothing leaves no record"
        );
        return;
    }
    let record = Mappings::read(&mappings_path(&fixture.state_dir()));
    assert!(
        record.is_ok(),
        "a driver write followed a record its reader refuses: {record:?}, writes {:?}",
        binder.kernel.writes.borrow()
    );
    binder.release(&[]).unwrap();
    assert_eq!(observed(&fixture, WIDE), (Some("nvme".into()), None));
}

/// Binds the fixture's ENI over `routes` as its IPv4 route listing and a
/// second address, `10.0.3.5/24`, then releases, and returns the commands
/// each `ip` process of the release read, processes and commands in order.
fn released_processes(routes: &str) -> Vec<Vec<String>> {
    released_processes_beside(routes, "")
}

/// [`released_processes`] with `host` as the complete route listing the
/// release's route read prints, where the bind's captures listed no route
/// of another device.
fn released_processes_beside(routes: &str, host: &str) -> Vec<Vec<String>> {
    let (_fixture, binder) = bound_beside_a_second_address(routes);
    if !host.is_empty() {
        let mut outputs = binder.kernel.outputs.borrow_mut();
        outputs.insert(ROUTE_READ[1].into(), Some(host.to_owned()));
    }
    processes_of_the_release(&binder)
}

/// Releases the record of `binder` and returns the commands each `ip`
/// process of the release read, processes and commands in order.
fn processes_of_the_release(binder: &Binder<FakeKernel>) -> Vec<Vec<String>> {
    binder.kernel.runs.borrow_mut().clear();
    binder.kernel.processes.borrow_mut().clear();
    binder.release(&[]).expect("the release");
    let runs = binder.kernel.runs.borrow();
    let starts = binder.kernel.processes.borrow();
    let ends = starts.iter().skip(1).copied().chain([runs.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|(start, end)| runs[*start..end].to_vec())
        .collect()
}

/// The route commands of each of `processes` that read one, a `route replace`
/// or a `route append`, processes and commands in order.
fn route_commands(processes: &[Vec<String>]) -> Vec<Vec<&String>> {
    processes
        .iter()
        .map(|commands| {
            let routes = commands.iter().filter(|command| {
                command.starts_with("ip route replace ") || command.starts_with("ip route append ")
            });
            routes.collect::<Vec<_>>()
        })
        .filter(|routes| !routes.is_empty())
        .collect()
}

/// The bind of [`released_processes`]: the fixture's ENI bound over `routes` as its IPv4 route listing and
/// the second address, with the fixture that holds its record.
fn bound_beside_a_second_address(routes: &str) -> (Fixture, Binder<FakeKernel>) {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let mut outputs = binder.kernel.outputs.borrow_mut();
    outputs.insert(
        SHOW_ADDR.into(),
        Some(ens6_listing(&[
            fake_links::ens6_address(),
            Address::inet("10.0.3.5", 24, "ens6").broadcast("10.0.3.255"),
        ])),
    );
    outputs.insert(SHOW_ROUTE.into(), Some(routes.to_owned()));
    drop(outputs);
    bind_eni(&binder, None, &FakeMetadata::new()).expect("the bind");
    (fixture, binder)
}

/// The first route command, among the commands each `ip` process read, whose
/// protocol, scope, realm or type of service `ip` writes as another value
/// than the word names. A route command is a `route replace` or a
/// `route append`: `ip` reads both through one parser and one state.
///
/// One `ip` process keeps, for each of those four attributes, the last name
/// it resolved and one result slot. A name equal to the kept name returns
/// the slot without a lookup, and a number is parsed into the same slot
/// while the kept name stays. So after a name, then a number, the same name
/// again returns the number, until another name of that attribute is
/// resolved. The state lasts for the process: every command of one
/// `ip -batch` shares it. `ip` reads a realm's word as a pair at its first
/// `/` and resolves each side in turn, and resolves the word of every other
/// attribute whole.
///
/// The judge takes a word for a number where it is decimal digits, or `0x`
/// or `0X` and hexadecimal digits, with or without one `+` or `-` ahead
/// of either: the forms the names check lets no names file name. It
/// takes every other word for a name, in each of the four attributes
/// and whatever name the process keeps. `ip` reads a type of
/// service that no name matches in base 16 whatever opens it, so `c`, `1a`
/// and `EF` are numbers on a host whose files name none of them. The judge
/// takes them for names all the same, on one premise: the file `ip` reads
/// names each such word that a release hands it. A release holds a part of
/// that premise: it refuses, ahead of its first command, the record whose
/// word behind `tos` is hexadecimal digits that none of the host's
/// `rt_dsfield` files names (`respells_tos`). So each such word a release
/// hands over is a name in one of those files, and the judge takes it for
/// one that the process keeps like any other. The release does not find out
/// which of the files `ip` reads (`names::respells_number`): where that file
/// does not name the word, the word is a number to `ip`, and the judge does
/// not flag the third command of `blue`, `1a`, `blue`, which `ip` writes at
/// the number of `1a`.
fn first_misread_name(processes: &[Vec<String>]) -> Option<&String> {
    /// The slot of the realm among the four attributes.
    const REALM: usize = 2;
    let numbered = |word: &str| {
        let unsigned = word.strip_prefix(['+', '-']).unwrap_or(word);
        match (unsigned.strip_prefix("0x")).or_else(|| unsigned.strip_prefix("0X")) {
            Some(digits) => {
                !digits.is_empty() && digits.bytes().all(|digit| digit.is_ascii_hexdigit())
            }
            None => !unsigned.is_empty() && unsigned.bytes().all(|digit| digit.is_ascii_digit()),
        }
    };
    processes.iter().find_map(|commands| {
        // Per attribute: the kept name, and whether a number was read since it was resolved.
        let mut kept: [Option<(&str, bool)>; 4] = [None; 4];
        commands.iter().find(|command| {
            let words: Vec<&str> = command.split(' ').collect();
            let ["ip", "route", "replace" | "append", _, rest @ ..] = &words[..] else {
                return false;
            };
            let mut misread = false;
            for (slot, names) in [
                ["proto", "protocol"],
                ["scope", "scope"],
                ["realm", "realms"],
                ["tos", "dsfield"],
            ]
            .iter()
            .enumerate()
            {
                let Some(text) = rest
                    .windows(2)
                    .find(|pair| names.contains(&pair[0]))
                    .map(|pair| pair[1])
                else {
                    continue;
                };
                // A realm word may hold a source and a destination realm, each resolved in turn; a
                // word of another attribute is one name or number, whatever it holds.
                for word in text.splitn(if slot == REALM { 2 } else { 1 }, '/') {
                    match &mut kept[slot] {
                        Some((name, stale)) if *name == word => misread |= *stale,
                        entry if !numbered(word) => *entry = Some((word, false)),
                        Some((_, stale)) => *stale = true,
                        // A number read while the process keeps no name makes no name stale.
                        None => {}
                    }
                }
            }
            misread
        })
    })
}

const TWO_PREFIX_ROUTES: [&str; 2] = [
    "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003",
    "10.0.3.0/24 proto kernel scope link src 10.0.3.5",
];

/// A device with two subnets holds each one's kernel prefix route, which
/// `ip` lists as `proto kernel`, and between them a link route a routing
/// agent added under a protocol number the host's protocol file does not
/// name, listed as `proto 250`. Replayed by one `ip` process in listing
/// order, the second `proto kernel` returns the number the process parsed
/// just before it, and the second prefix route comes back at protocol 250
/// with the batch reporting success. Release restores each recorded route
/// at the protocol, scope, realm and type of service its words name.
#[test]
fn a_named_protocol_replayed_after_a_numbered_one_keeps_its_own_number() {
    let [first, second] = TWO_PREFIX_ROUTES;
    let processes = released_processes(&format!(
        "{first}\n10.0.2.0/24 proto 250 scope link\n{second}\n"
    ));
    let replayed: Vec<&String> = processes
        .iter()
        .flatten()
        .filter(|command| command.starts_with("ip route replace "))
        .collect();
    assert_eq!(
        replayed,
        [
            "ip route replace 10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 dev if6",
            "ip route replace 10.0.2.0/24 proto 250 scope link dev if6",
            "ip route replace 10.0.3.0/24 proto kernel scope link src 10.0.3.5 dev if6",
        ],
        "release replays the three recorded routes"
    );
    let misread = first_misread_name(&processes);
    assert!(
        misread.is_none(),
        "ip writes {misread:?} at the number its process read before it\n{processes:#?}"
    );
}

/// The same hazard through an appended route. Another device holds a route
/// under the key of the numbered route at the release, so that route is
/// appended, between the replaces of the two prefix routes. `ip` reads an
/// append's words through the state a replace's leave, so the second
/// `proto kernel` still starts a process of its own.
#[test]
fn a_named_protocol_replayed_after_a_numbered_route_that_is_appended_keeps_its_own_number() {
    let [first, second] = TWO_PREFIX_ROUTES;
    let processes = released_processes_beside(
        &format!("{first}\n10.0.2.0/24 proto 250 scope link\n{second}\n"),
        "10.0.2.0/24 dev ens7 proto static scope link \n\
         local 10.0.1.5 dev ens6 table local proto kernel scope host src 10.0.1.5 \n",
    );
    assert_eq!(
        route_commands(&processes),
        [
            vec![
                "ip route replace 10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 dev if6",
                "ip route append 10.0.2.0/24 proto 250 scope link dev if6",
            ],
            vec!["ip route replace 10.0.3.0/24 proto kernel scope link src 10.0.3.5 dev if6"],
        ],
        "the route commands of each process that ran one"
    );
    let misread = first_misread_name(&processes);
    assert!(
        misread.is_none(),
        "ip writes {misread:?} at the number its process read before it\n{processes:#?}"
    );
}

/// A type of service that is hexadecimal digits alone, where the host's
/// table holds no such name. `ip` reads `c` in base 16 there and never
/// prints one so: it prints a name, or `0x` and two digits. For a record
/// that holds `tos c` between two routes at `tos bulk`, the release cannot
/// tell the word's value now: the host's table named `c` at the capture
/// and no longer does, or another hand wrote the record. The release
/// refuses the record ahead of any command: it
/// starts no `ip` program, feeds none a command and writes no driver file,
/// and the record stays byte for byte. The hazard of a number between two
/// routes under one name stays with the case below, which replays `0x0c`
/// between two routes at `tos bulk`.
#[test]
fn a_record_with_an_unnamed_bare_hexadecimal_type_of_service_is_refused_ahead_of_any_command() {
    let [first, second] = TWO_PREFIX_ROUTES;
    let (fixture, binder) = bound_beside_a_second_address(&format!(
        "{first}\n10.0.2.0/24 tos bulk scope link\n10.0.4.0/24 tos c scope link\n\
         10.0.5.0/24 tos bulk scope link\n{second}\n"
    ));
    let record = fs::read(mappings_path(&fixture.state_dir())).unwrap();
    let started = binder.kernel.starts.borrow().len();
    binder.kernel.runs.borrow_mut().clear();
    binder.kernel.processes.borrow_mut().clear();
    binder.kernel.writes.borrow_mut().clear();
    let answer = binder.release(&[]).map_err(|error| error.to_string());
    assert_eq!(answer, Err("Mappings(Format(\"eni.routes\"))".to_owned()));
    assert_eq!(*binder.kernel.runs.borrow(), Vec::<String>::new());
    assert_eq!(binder.kernel.processes.borrow().len(), 0);
    assert_eq!(binder.kernel.starts.borrow().len(), started);
    assert!(binder.kernel.writes.borrow().is_empty());
    assert_eq!(
        fs::read(mappings_path(&fixture.state_dir())).unwrap(),
        record
    );
}

/// A type of service is one whole word to `ip`, which takes a realm's word
/// alone apart at `/`. On a host whose table names a type of service
/// `0x0c/0x0c`, a route under that name, a route at the number `0x0c` and
/// a third under the name again are a name, a number and the name read
/// again, and one `ip` process would write the third at the number 12. So
/// the third opens a process of its own, as the second `bulk` does behind
/// `0x0c` in the control.
#[test]
fn a_type_of_service_named_with_a_slash_replayed_after_a_number_keeps_its_own_number() {
    let [first, second] = TWO_PREFIX_ROUTES;
    for name in ["0x0c/0x0c", "bulk"] {
        let processes = released_processes(&format!(
            "{first}\n10.0.2.0/24 tos {name} scope link\n10.0.4.0/24 tos 0x0c scope link\n\
             10.0.5.0/24 tos {name} scope link\n{second}\n"
        ));
        let again = format!("ip route replace 10.0.5.0/24 tos {name} scope link dev if6");
        let opened: Vec<&String> = (processes.iter())
            .filter_map(|commands| commands.first())
            .collect();
        assert!(
            opened.contains(&&again),
            "the second `tos {name}` opens a process: {processes:#?}"
        );
        let misread = first_misread_name(&processes);
        assert!(
            misread.is_none(),
            "ip writes {misread:?} at the number its process read before it\n{processes:#?}"
        );
    }
}

/// A host's table can name a type of service in hexadecimal digits that
/// open with a digit: the names check takes the entry `16 1a`, and `ip`
/// then reads `tos 1a` as the name of 16 where it reads the number 26 on a
/// host without the entry. The record holds a route at `tos 1a`, a route
/// at the number `0x0c` and a third at `tos 1a`. While the host's table
/// holds no such entry the word is a number in another form than `0x` and
/// its digits, and the release refuses the record, which stays for the
/// release that follows. Beside the entry the three routes are a name, a
/// number and the name read again, and one `ip` process would write the
/// third at 12. So the release replays the recorded routes through two
/// processes, and the second opens with the command of the second
/// `tos 1a`. The case holds the route commands of each process whole and
/// in order, so a replay that loses a route, or hands one to the other
/// process, fails it, beside what the name judge says of the processes.
#[test]
fn a_type_of_service_named_in_hexadecimal_digits_replayed_after_a_number_opens_a_process() {
    let [first, second] = TWO_PREFIX_ROUTES;
    let (fixture, binder) = bound_beside_a_second_address(&format!(
        "{first}\n10.0.2.0/24 tos 1a scope link\n10.0.4.0/24 tos 0x0c scope link\n\
         10.0.5.0/24 tos 1a scope link\n{second}\n"
    ));
    let unnamed = binder.release(&[]).map_err(|error| error.to_string());
    assert_eq!(unnamed, Err("Mappings(Format(\"eni.routes\"))".to_owned()));
    fixture.file("etc/iproute2/rt_dsfield", "16\t1a\n");
    let processes = processes_of_the_release(&binder);
    assert_eq!(
        route_commands(&processes),
        [
            vec![
                "ip route replace 10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 dev if6",
                "ip route replace 10.0.2.0/24 tos 1a scope link dev if6",
                "ip route replace 10.0.4.0/24 tos 0x0c scope link dev if6",
            ],
            vec![
                "ip route replace 10.0.5.0/24 tos 1a scope link dev if6",
                "ip route replace 10.0.3.0/24 proto kernel scope link src 10.0.3.5 dev if6",
            ],
        ],
        "the route commands of each process that ran one"
    );
    let misread = first_misread_name(&processes);
    assert!(
        misread.is_none(),
        "ip writes {misread:?} at the number its process read before it\n{processes:#?}"
    );
}

/// The same hazard through the scope: a link route at a scope number the
/// host does not name, listed between two `scope link` routes, makes one
/// `ip` process write the later prefix route at that number. The kernel then
/// finds no link-scope route to a gateway in that prefix and refuses the
/// gateway route, so the batch fails with the routes after it unrestored.
#[test]
fn a_named_scope_replayed_after_a_numbered_one_keeps_its_own_number() {
    let [first, second] = TWO_PREFIX_ROUTES;
    let processes = released_processes(&format!(
        "{first}\n10.0.2.0/24 scope 100\n{second}\n10.9.0.0/16 via 10.0.3.1\n"
    ));
    let misread = first_misread_name(&processes);
    assert!(
        misread.is_none(),
        "ip writes {misread:?} at the number its process read before it\n{processes:#?}"
    );
}

/// A state in which no name follows a number of its attribute replays its
/// routes through one batch: names alone, and numbers listed after every
/// name. The release is then six `ip` processes: the read of the tool's
/// version, the link listing, the
/// batch of the MTU, the link state and the addresses, the route read's
/// route listings and its link listing, and
/// the batch of the routes.
#[test]
fn routes_without_a_name_after_a_number_replay_through_one_batch() {
    let [first, second] = TWO_PREFIX_ROUTES;
    for routes in [
        format!("{first}\n10.0.2.0/24 proto static scope link\n{second}\n"),
        format!(
            "{first}\n{second}\n10.0.2.0/24 proto 250 scope 100\n10.0.4.0/24 proto 7 scope 253\n"
        ),
    ] {
        let processes = released_processes(&routes);
        assert_eq!(first_misread_name(&processes), None, "{processes:#?}");
        let [version, listing, state, read, links, replay] = &processes[..] else {
            panic!(
                "the tool's version, the link listing, the batch ahead of the route read, the read's \
                 two processes and one batch of routes: {processes:#?}"
            );
        };
        assert_eq!(version[..], [fake_links::VERSION]);
        assert_eq!(listing[..], [fake_links::LINKS]);
        assert_eq!(read[..], ROUTE_READ[..2]);
        assert_eq!(links[..], ROUTE_READ[2..]);
        let routed = |batch: &[String]| {
            batch
                .iter()
                .filter(|command| command.starts_with("ip route replace "))
                .count()
        };
        assert_eq!(
            (routed(state), routed(replay), replay.len()),
            (0, routes.lines().count(), routes.lines().count()),
            "(route commands ahead of the read, route commands behind it, commands behind it): {processes:#?}"
        );
    }
}

/// The name judge follows `ip`: a name read again after a number in one
/// process is misread, whichever of the four attributes it belongs to; a
/// number alone, another name resolved in between, or a process of its own
/// for the later command leaves every word at its value.
#[test]
fn the_name_judge_flags_a_name_read_again_after_a_number_in_one_process() {
    let run = |text: &str| text.to_owned();
    let kernel = run("ip route replace 10.0.1.0/24 proto kernel scope link dev if6");
    let numbered_protocol = run("ip route replace 10.0.2.0/24 proto 250 scope link dev if6");
    let again = run("ip route replace 10.0.3.0/24 proto kernel scope link dev if6");
    let one_process = [vec![
        kernel.clone(),
        numbered_protocol.clone(),
        again.clone(),
    ]];
    assert_eq!(first_misread_name(&one_process), Some(&one_process[0][2]));
    let appended = [vec![
        kernel.clone(),
        run("ip route append 10.0.2.0/24 proto 250 scope link dev if6"),
        again.clone(),
    ]];
    assert_eq!(first_misread_name(&appended), Some(&appended[0][2]));
    let appended_again = [vec![
        kernel.clone(),
        numbered_protocol.clone(),
        run("ip route append 10.0.3.0/24 proto kernel scope link dev if6"),
    ]];
    assert_eq!(
        first_misread_name(&appended_again),
        Some(&appended_again[0][2])
    );
    let apart = [
        vec![kernel.clone()],
        vec![numbered_protocol.clone()],
        vec![again.clone()],
    ];
    assert_eq!(first_misread_name(&apart), None);
    let fresh_for_the_last = [vec![kernel.clone(), numbered_protocol.clone()], vec![again]];
    assert_eq!(first_misread_name(&fresh_for_the_last), None);
    let another_name_between = [vec![
        kernel,
        numbered_protocol,
        run("ip route replace 10.0.4.0/24 proto static scope link dev if6"),
        run("ip route replace 10.0.5.0/24 proto kernel scope link dev if6"),
    ]];
    assert_eq!(first_misread_name(&another_name_between), None);
    let numbers_alone = [vec![
        run("ip route replace 10.0.2.0/24 proto 250 scope 253 dev if6"),
        run("ip route replace 10.0.6.0/24 proto 7 scope 100 tos 0x10 realm 5/6 dev if6"),
        run("ip route replace 10.0.7.0/24 proto 250 scope 253 dev if6"),
    ]];
    assert_eq!(first_misread_name(&numbers_alone), None);
    for (first, between) in [
        ("scope link", "scope 100"),
        ("proto kernel scope link", "proto +250 scope link"),
        ("proto kernel scope link", "proto -0 scope link"),
        ("proto kernel scope link", "proto 0Xfa scope link"),
        ("tos AF11 scope link", "tos 0x10 scope link"),
        ("dsfield AF11 scope link", "tos 0x10 scope link"),
        ("tos 1a scope link", "tos 0x0c scope link"),
        ("tos 0x0c/0x0c scope link", "tos 0x0c scope link"),
        ("tos 0x+e scope link", "tos 0x0c scope link"),
        ("scope 7/7", "scope 7"),
        ("scope link realm red", "scope link realm 9"),
    ] {
        let named = format!("ip route replace 10.0.1.0/24 {first} dev if6");
        let one_process = [vec![
            named.clone(),
            format!("ip route replace 10.0.2.0/24 {between} dev if6"),
            named,
        ]];
        assert_eq!(
            first_misread_name(&one_process),
            Some(&one_process[0][2]),
            "{first} after {between}"
        );
    }
    // A type of service of hexadecimal digits is a name like any other, whatever name the process kept
    // when it read the word, on the judge's premise that the file `ip` reads names it. The process
    // keeps it in that name's place: a number behind it makes it stale, and the name kept before it is
    // looked up anew when it is read again. Each command has a destination of its own, and `flagged`
    // gives the place of the flagged command among them.
    let flagged = |services: &[&str]| {
        let process = [(services.iter().zip(1..))
            .map(|(service, net)| {
                format!("ip route replace 10.0.{net}.0/24 tos {service} scope link dev if6")
            })
            .collect::<Vec<_>>()];
        let misread = first_misread_name(&process)?;
        (process[0].iter().zip(1..))
            .find(|(command, _)| *command == misread)
            .map(|(_, place)| place)
    };
    assert_eq!(
        [
            flagged(&["blue", "1a", "0x0c", "1a"]),
            flagged(&["CS1", "EF", "0x10", "EF"]),
            flagged(&["blue", "1a", "blue"]),
            flagged(&["1a", "EF", "1a"]),
        ],
        [Some(4), Some(4), None, None],
        "the command flagged in `blue, 1a, 0x0c, 1a`, in `CS1, EF, 0x10, EF`, in `blue, 1a, blue` and \
         in `1a, EF, 1a`"
    );
    // A realm pair resolves its source realm, then its destination realm, through the one slot.
    let pairs = [vec![
        run("ip route replace 10.0.1.0/24 scope link realms red/blue dev if6"),
        run("ip route replace 10.0.2.0/24 scope link realms 9/7 dev if6"),
        run("ip route replace 10.0.3.0/24 scope link realms blue/red dev if6"),
    ]];
    assert_eq!(first_misread_name(&pairs), Some(&pairs[0][2]));
}

/// Binds the fixture's volume alone, running `change` once as the record's
/// rename is reached: after the first check and before the second. Returns
/// the bind's result and whether the kernel's write log is empty. `change`
/// may write the fixture's device attributes; a record write or removal
/// inside it reaches a step while the script is borrowed and panics.
fn bind_changing_between_checks(
    fixture: &Fixture,
    change: impl FnOnce() + 'static,
) -> (Result<(), BindError>, bool) {
    let binder = new_binder(fixture);
    let mut change = Some(change);
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(move |step| {
            if step == RecordStep::Rename
                && let Some(change) = change.take()
            {
                change();
            }
        }),
    }));
    let bound = bind_volume(&binder, VOLUME, ALLOWLISTED);
    let script = SCRIPT.take().unwrap();
    assert!(
        script
            .reached
            .iter()
            .any(|(step, _)| *step == RecordStep::Rename),
        "the change ran between the checks"
    );
    (bound.map(drop), untouched(&binder))
}

/// A `driver_override` another actor writes between a bind's two checks
/// leaves the controller on `nvme` with every attribute readable, so the
/// second check resolves it, in a state other than the recorded one: the
/// bind refuses with `Changed` before any driver write, leaves the
/// controller on `nvme` under that override and removes its record.
#[test]
fn an_override_changed_between_the_checks_refuses_before_any_driver_write() {
    let fixture = Fixture::new(4096);
    let attribute = fixture.host.pci(BDF).join("driver_override");
    let (refused, untouched) = bind_changing_between_checks(&fixture, move || {
        fs::write(&attribute, "nvme\n").unwrap();
    });
    assert!(matches!(refused, Err(BindError::Changed)), "{refused:?}");
    assert!(untouched, "no driver write");
    assert_eq!(
        observed(&fixture, BDF),
        (Some("nvme".into()), Some("nvme".into())),
        "the controller stays on its kernel driver with the override the other actor wrote"
    );
    assert!(!mappings_path(&fixture.state_dir()).exists());
}

/// A namespace size or logical block size that changes between a bind's two
/// checks leaves the controller resolvable, with a geometry other than the
/// one the first check recorded: the bind refuses with `Changed` before any
/// driver write, leaves the controller on `nvme` and removes its record.
#[test]
fn a_geometry_changed_between_the_checks_refuses_before_any_driver_write() {
    type Change = (&'static str, String);
    let changes: [Change; 2] = [
        ("size", format!("{}\n", (32u64 << 30) / 512)),
        ("queue/logical_block_size", "512\n".to_owned()),
    ];
    for (attribute, value) in changes {
        let fixture = Fixture::new(4096);
        let path = fixture
            .host
            .sys
            .join("class/nvme/nvme1/nvme1n1")
            .join(attribute);
        let (refused, untouched) = bind_changing_between_checks(&fixture, move || {
            fs::write(&path, value).unwrap();
        });
        assert!(
            matches!(refused, Err(BindError::Changed)),
            "{attribute}: {refused:?}"
        );
        assert!(untouched, "{attribute}: no driver write");
        assert_eq!(observed(&fixture, BDF), (Some("nvme".into()), None));
        assert!(!mappings_path(&fixture.state_dir()).exists());
    }
}

/// With an empty change at the record's rename, the second check finds the
/// controller as the first check recorded it and the bind moves it to
/// `vfio-pci`, so the refusals of binds run through the same hook come from
/// the changes they make.
#[test]
fn a_controller_unchanged_between_the_checks_is_moved() {
    let fixture = Fixture::new(4096);
    let (bound, untouched) = bind_changing_between_checks(&fixture, || {});
    assert!(bound.is_ok(), "{bound:?}");
    assert!(!untouched, "the driver writes follow the second check");
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("vfio-pci"));
}

/// A third driver, beside the ENI's original `ena` and `vfio-pci`.
const THIRD: &str = "uio_pci_generic";

/// Release unbinds a device only from `vfio-pci`, even one whose group guard
/// it holds. The controller and the ENI are bound, and release opens the ENI's
/// group guard before its first write. Right after the controller's restore
/// binds it to `nvme`, the ENI is moved from `vfio-pci` onto a third driver,
/// so the ENI's restore reads that driver: release returns `Changed`, writes
/// for the controller alone, leaves the ENI on the third driver and keeps
/// the record.
#[test]
fn release_refuses_a_guarded_eni_its_restore_finds_on_a_third_driver() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, Some(VOLUME), &FakeMetadata::new()).unwrap();
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("vfio-pci"));
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("vfio-pci"));

    let third = fixture.host.sys.join("bus/pci/drivers").join(THIRD);
    owner_dir(&third).unwrap();
    let link = fixture.host.pci(ENI_BDF).join("driver");
    binder.kernel.after_write.replace(Some((
        "nvme/bind",
        Box::new(move || {
            fs::remove_file(&link).unwrap();
            symlink(&third, &link).unwrap();
        }),
    )));
    binder.kernel.group_opens.borrow_mut().clear();
    let writes = binder.kernel.writes.borrow().len();

    let released = binder.release(&[]);

    let guard = fixture
        .host
        .dev
        .join("vfio")
        .join(format!("noiommu-{}", group_of(ENI_BDF)));
    assert!(
        binder
            .kernel
            .group_opens
            .borrow()
            .iter()
            .any(|(node, at)| *node == guard && *at == writes),
        "release opened the ENI's group guard before its first write"
    );
    assert_eq!(
        observed(&fixture, BDF).0.as_deref(),
        Some("nvme"),
        "the controller's restore ran, and the move with it"
    );
    assert!(
        matches!(released, Err(BindError::Changed)),
        "a guarded device found on a third driver refuses the restore: {released:?}"
    );
    let after = &binder.kernel.writes.borrow()[writes..];
    assert!(
        after
            .iter()
            .all(|(path, value)| !path.contains(ENI_BDF) && value != ENI_BDF),
        "no write for the device found on a third driver: {after:?}"
    );
    assert_eq!(
        observed(&fixture, ENI_BDF).0.as_deref(),
        Some(THIRD),
        "the device stays on the driver the restore found"
    );
    assert!(
        mappings_path(&fixture.state_dir()).exists(),
        "the record stays for a retry"
    );
}

#[test]
fn each_refusal_prints_its_first_line_from_its_name() {
    let state = DeviceState {
        bdf: BDF.to_owned(),
        driver: Some("nvme".to_owned()),
        driver_override: None,
    };
    let kernel = KernelFault::Release {
        running: "6.1.0-other".to_owned(),
        approved: RELEASE.to_owned(),
    };
    let state_line =
        format!("DeviceState {{ bdf: \"{BDF}\", driver: Some(\"nvme\"), driver_override: None }}");
    let cases: Vec<(BindError, String)> = vec![
        (
            BindError::Lock(io::ErrorKind::WouldBlock.into()),
            "Lock(Kind(WouldBlock)): operation would block".to_owned(),
        ),
        (
            BindError::OtherOwner {
                bdf: BDF.to_owned(),
                state_dir: "/run/other".into(),
                record: OtherRecord::Running,
            },
            format!("OtherOwner {{ bdf: \"{BDF}\", state_dir: \"/run/other\" }}"),
        ),
        (
            BindError::RecordChanged {
                state_dir: "/run/other".into(),
            },
            "RecordChanged { state_dir: \"/run/other\" }".to_owned(),
        ),
        (
            BindError::AlreadyBound {
                state_dir: "/run/kestrike".into(),
                requested_volume: Some("vol-0123456789abcdef0".to_owned()),
            },
            "AlreadyBound: a mappings record exists in \"/run/kestrike\"; the requested bind of \
             volume \"vol-0123456789abcdef0\" was not performed"
                .to_owned(),
        ),
        (BindError::Request, "Request".to_owned()),
        (
            BindError::Wc(WcError::Kernel(kernel.clone())),
            "Wc(Kernel)".to_owned(),
        ),
        (
            BindError::Wc(WcError::Loaded("vfio_pci".to_owned())),
            "Wc(Loaded(\"vfio_pci\"))".to_owned(),
        ),
        (
            BindError::Identity(IdentityError::NotFound),
            "identity: not-found".to_owned(),
        ),
        (
            BindError::Eni(EniError::NextHop(Ipv4Addr::new(10, 0, 0, 1))),
            "Eni(NextHop(10.0.0.1))".to_owned(),
        ),
        (BindError::Changed, "Changed".to_owned()),
        (BindError::Posture, "Posture".to_owned()),
        (BindError::Group, "Group".to_owned()),
        (BindError::Host, "Host".to_owned()),
        (
            BindError::Mappings(MappingsError::Io(io::ErrorKind::NotFound.into())),
            "Mappings(Io(Kind(NotFound))): entity not found".to_owned(),
        ),
        (
            BindError::Mappings(MappingsError::Format("state directory")),
            "Mappings(Format(\"state directory\"))".to_owned(),
        ),
        (
            BindError::NotRecorded(state.clone()),
            format!("NotRecorded({state_line})"),
        ),
        (
            BindError::Network(state.clone()),
            format!("Network({state_line})"),
        ),
        (
            BindError::Unrestored(Box::new((BindError::Changed, BindError::Host))),
            "Unrestored((Changed, Host))".to_owned(),
        ),
        (
            BindError::Unrestored(Box::new((
                BindError::Step {
                    step: "unbind",
                    error: Some(io::ErrorKind::NotFound.into()),
                    state: state.clone(),
                },
                BindError::Unrestored(Box::new((
                    BindError::Wc(WcError::Kernel(kernel.clone())),
                    BindError::Wc(WcError::ManifestModule(ModuleLine::Form)),
                ))),
            ))),
            format!(
                "Unrestored((Step {{ step: \"unbind\", error: Some(Kind(NotFound)), state: \
                 {state_line} }}, Unrestored((Wc(Kernel), Wc(Manifest(\"module\"))))))"
            ),
        ),
        (
            BindError::Step {
                step: "unbind",
                error: Some(io::ErrorKind::NotFound.into()),
                state: state.clone(),
            },
            format!("unbind failed: entity not found; device now {state_line}"),
        ),
        (
            BindError::Step {
                step: "bind",
                error: None,
                state: state.clone(),
            },
            format!("bind did not take effect; device now {state_line}"),
        ),
        (BindError::VfioInUse, "VfioInUse".to_owned()),
        (
            BindError::VfioGroup("node"),
            "VfioGroup(\"node\")".to_owned(),
        ),
        (BindError::Wc(WcError::Mapping), "Wc(Mapping)".to_owned()),
        (
            BindError::Wc(WcError::Unverifiable),
            "Wc(Unverifiable)".to_owned(),
        ),
        (
            BindError::Wc(WcError::Module("vfio".to_owned())),
            "Wc(Module(\"vfio\"))".to_owned(),
        ),
        (
            BindError::Wc(WcError::Interface("iommu")),
            "Wc(Interface(\"iommu\"))".to_owned(),
        ),
        (
            BindError::Wc(WcError::Manifest("owner")),
            "Wc(Manifest(\"owner\"))".to_owned(),
        ),
        (
            BindError::Wc(WcError::ManifestFile {
                step: ManifestStep::Read,
                kind: io::ErrorKind::InvalidData,
                os_error: None,
            }),
            "Wc(Manifest(\"file\"))".to_owned(),
        ),
        (
            BindError::Wc(WcError::ManifestModule(ModuleLine::Equals)),
            "Wc(Manifest(\"module\"))".to_owned(),
        ),
    ];
    for (error, line) in cases {
        assert_eq!(error.to_string(), line, "{error:?}");
    }
}

#[test]
fn a_release_reports_the_staging_entries_its_lock_kept_beside_its_result() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    let staged = fixture.state_dir().join("authority.tmp");
    fs::write(&staged, b"a cut authority record").unwrap();
    let (released, kept) = binder.release_kept(&[]);
    released.unwrap();
    let kept: Vec<String> = kept.iter().map(ToString::to_string).collect();
    assert_eq!(
        kept,
        ["kept the staging entry \"authority.tmp\": bytes its record's proof refuses"]
    );
    assert_eq!(fs::read(&staged).unwrap(), b"a cut authority record");
    assert!(!mappings_path(&fixture.state_dir()).exists());
}

#[test]
fn a_release_of_a_directory_with_no_record_is_told_apart_only_to_the_caller_that_asks() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let kind = |ended: Result<Option<Released>, BindError>| match ended {
        Ok(found) => Ok(found),
        Err(BindError::Mappings(MappingsError::Io(error))) => Err(error.kind()),
        Err(other) => panic!("another refusal than the record's read: {other}"),
    };
    let entries = || {
        let listed = fs::read_dir(fixture.state_dir()).unwrap();
        let mut names: Vec<_> = listed.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let found = kind(binder.release_found(&[]).0);
    let unmade = entries();
    let kept = kind(binder.release_kept(&[]).0.map(Some));
    let plain = kind(binder.release(&[]).map(|()| None));
    let locked = (kind(binder.release_found(&[]).0), entries());
    let holder = super::fixture::acquired_once_free(&fixture.state_dir()).unwrap();
    let beside = binder.release_found(&[]).0;
    drop(holder);
    let mut away = new_binder(&fixture);
    away.state_dir = fixture.state_dir().join("away");
    let unopened = away.release_found(&[]).0;
    let record = mappings_path(&fixture.state_dir());
    symlink(fixture.state_dir().join("absent"), &record).unwrap();
    let over_a_link = binder.release_found(&[]).0;
    fs::remove_file(&record).unwrap();
    bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    let bound = kind(binder.release_found(&[]).0);
    assert_eq!(
        (found, kept, plain, bound),
        (
            Ok(None),
            Err(io::ErrorKind::NotFound),
            Err(io::ErrorKind::NotFound),
            Ok(Some(Released::Restored)),
        ),
        "(release_found with no record, release_kept there, release there, release_found over a bind)"
    );
    assert_eq!(
        (unmade, locked),
        (Vec::new(), (Ok(None), vec![super::LOCK_NAME.into()])),
        "(the entries behind release_found in a directory with no lock file, release_found and the \
         entries where the lock file stands)"
    );
    assert!(
        matches!(over_a_link, Err(BindError::Mappings(_))),
        "a link at the record's name is a refusal of the read: {over_a_link:?}"
    );
    assert!(
        matches!(&beside, Err(BindError::Lock(held)) if held.kind() == io::ErrorKind::WouldBlock),
        "release_found beside a held lock in a directory with no record: {beside:?}"
    );
    assert!(
        matches!(&unopened, Err(BindError::Lock(lost)) if lost.kind() == io::ErrorKind::NotFound),
        "release_found of a state directory that does not stand: {unopened:?}"
    );
}

/// The state directory starts empty. With either `nfs` or `unreadable_type`, `release_found` returns the owner
/// lock's `PermissionDenied` and the directory stays empty.
#[test]
fn a_release_of_a_vacant_directory_on_a_refused_file_system_answers_the_lock_s_refusal() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    for reader in [nfs as super::binder::TypeReader, unreadable_type] {
        super::binder::STAND_IN_TYPE.set(Some(reader));
        let found = binder.release_found(&[]).0;
        super::binder::STAND_IN_TYPE.set(None);
        let denied = io::ErrorKind::PermissionDenied;
        assert!(
            matches!(&found, Err(BindError::Lock(error)) if error.kind() == denied),
            "{found:?}"
        );
    }
    let entries = fs::read_dir(fixture.state_dir()).unwrap().count();
    assert_eq!(entries, 0, "the entries behind both refusals");
}

/// A record of an earlier boot of the fixture's instance for its volume's controller, which stands on the
/// kernel's driver, so a release clears the record with no bind ahead of it. The lines stand in the reverse of
/// the writer's order, so these bytes are not the ones the decoded record encodes to.
const EARLIER_RECORD: &str = "nvme.pci=1d0f:8061\n\
    nvme.serial=vol0123456789abcdef0\n\
    nvme.kind=ebs\n\
    nvme.original_override=\n\
    nvme.original_driver=nvme\n\
    nvme.capacity=68719476736\n\
    nvme.sector_size=512\n\
    nvme.nsid=1\n\
    nvme.bdf=0000:00:1f.0\n\
    nvme.volume=vol-0123456789abcdef0\n\
    wc.modules=vfio_pci:/lib/modules/6.1.0-wc/extra/vfio-pci.ko:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb:4C1D2E3F4A5B6C7D8E9F0A1\n\
    wc.patch=wc-1\n\
    wc.config_sha256=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n\
    wc.kernel=6.1.0-wc\n\
    boot=6f2a9a1c-0000-4000-8000-000000000000\n\
    instance=i-0123456789abcdef0\n\
    format=4\n";
/// The boot ID [`EARLIER_RECORD`] holds.
const EARLIER_BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000000";
/// The SHA-256 of the 575 bytes of [`EARLIER_RECORD`], as `sha256sum` prints it for a file that holds them.
const EARLIER_RECORD_SHA256: &str =
    "55a598b99f3995ff88b86e0da04ac57858527cdd35d454042fbdb0f6e0e94a45";

/// THE RELEASE'S RECORD: a release returns the SHA-256 of exactly the bytes it decoded under the owner lock,
/// and of no earlier and no later read. Another record stands under the record's name until the step that
/// reads it under the lock, and a copy of that other record is renamed over the name once the locked read has
/// pinned its file. So a release that reported the digest of a read ahead of that step, or of a second read
/// by the name behind the pin, would return the other record's, and one that reported the digest of the
/// decoded record written again would return that of other bytes than the file held.
#[test]
fn a_release_returns_the_sha256_of_the_record_bytes_it_decoded_under_the_owner_lock() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let path = mappings_path(&binder.state_dir);
    let other = EARLIER_RECORD.replace(EARLIER_BOOT, LATER_BOOT);
    let staged = fixture.root.join("staged-record");
    record_at(&path, &other).unwrap();
    record_at(&staged, &other).unwrap();
    let (at, from) = (path.clone(), staged.clone());
    let ahead = super::replay_control::ahead_of("readRecord", move || {
        fs::write(&at, EARLIER_RECORD).unwrap();
        let renamed = Box::new(move || fs::rename(&from, &at).unwrap());
        super::held_directory::PINNED.set(Some(renamed));
    });
    let released = binder.release_digested(&[], None).0;
    drop(ahead);
    assert_eq!(
        released.map_err(|error| format!("{error:?}")),
        Ok((
            Released::Cleared {
                boot: EARLIER_BOOT.to_owned()
            },
            EARLIER_RECORD_SHA256.to_owned()
        )),
        "the release clears the record put in place ahead of its locked read and returns that record's digest"
    );
    assert!(
        !staged.exists(),
        "the other record took the name behind the locked read's pin"
    );
    assert!(!path.exists(), "the release removed its record");
}

/// A release that is given no expected digest consumes the record its locked read decodes. A caller of such
/// a release holds two digests: the one of its own read of the record and the one the release returns. Where
/// other bytes replace the record between such a read and the release's read under the owner lock, the two
/// differ, and the release's is the digest a read of the replacement's bytes returns. The hardware release
/// case gives its releases the digest of its own read, and a release that is given one refuses the
/// replacement. The replacement here is the bound record with its first line last: other bytes that decode
/// to the same record.
#[test]
fn a_record_replaced_behind_a_caller_s_read_gives_the_release_the_replacement_s_sha256() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, None, &FakeMetadata::new()).unwrap();
    let path = mappings_path(&binder.state_dir);
    let (_, selected) = Mappings::read_digested(&path).unwrap();
    let bound = fs::read_to_string(&path).unwrap();
    let (first, rest) = bound.split_once('\n').unwrap();
    let replacement = format!("{rest}{first}\n");
    let beside = fixture.root.join("replacement");
    fs::write(&beside, &replacement).unwrap();
    let (_, replaced) = Mappings::read_digested(&beside).unwrap();
    let at = path.clone();
    let ahead = super::replay_control::ahead_of("readRecord", move || {
        fs::write(&at, replacement).unwrap();
    });
    let (outcome, released) = binder.release_digested(&[], None).0.unwrap();
    drop(ahead);
    assert_ne!(
        selected, released,
        "the caller's read and the release decoded different bytes"
    );
    assert_eq!((outcome, released), (Released::Restored, replaced));
}

/// THE RELEASE'S RECORD: a release that is given an expected digest changes no driver, network state or
/// record unless the record it decoded under the owner lock has that digest. The caller holds the digest of
/// the bound record, and other bytes take the record's name ahead of the step that reads it under the lock:
/// the bound record with its first line last, which decodes to the same record and names the same device,
/// and a record of an earlier boot for another device, which a release would clear. The lock of the device
/// the replacement names is held through the attempt, so a release that went on to its device locks would
/// return `Lock`.
///
/// The refusal is `RecordChanged` with the binder's own directory, with nothing written or started, the
/// ENI still on `vfio-pci` and the replacement's bytes in the file. A release that ignores the expected
/// digest, one that compares behind its device locks or in its restore alone, one that compares the decoded
/// record or its device's address, and one that compares the digest of a read ahead of the owner lock each
/// return `Lock` for a row here. Once the lock is free, the same release with the replacement's own digest
/// consumes the replacement.
#[test]
fn a_release_given_an_expected_sha256_refuses_a_replaced_record_ahead_of_its_device_locks() {
    let (mut seen, mut wanted) = (Vec::new(), Vec::new());
    for earlier in [false, true] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        bind_eni(&binder, None, &FakeMetadata::new()).unwrap();
        let path = mappings_path(&binder.state_dir);
        let (_, selected) = Mappings::read_digested(&path).unwrap();
        let beside = fixture.root.join("replacement");
        let (replacement, named, replaced, outcome) = if earlier {
            let (digest, boot) = (EARLIER_RECORD_SHA256.to_owned(), EARLIER_BOOT.to_owned());
            let outcome = Released::Cleared { boot };
            (EARLIER_RECORD.to_owned(), BDF, digest, outcome)
        } else {
            let bound = fs::read_to_string(&path).unwrap();
            let (first, rest) = bound.split_once('\n').unwrap();
            let reordered = format!("{rest}{first}\n");
            fs::write(&beside, &reordered).unwrap();
            let (_, digest) = Mappings::read_digested(&beside).unwrap();
            (reordered, ENI_BDF, digest, Released::Restored)
        };
        assert_ne!(selected, replaced, "the replacement holds other bytes");
        let before = kernel_logs(&binder);
        let held = fixture.lock_device(named);
        let (at, bytes) = (path.clone(), replacement.clone());
        let ahead = super::replay_control::ahead_of("readRecord", move || {
            fs::write(&at, bytes).unwrap();
        });
        let refused = binder.release_digested(&[], Some(&selected)).0;
        drop(ahead);
        let refusal = (
            refusal_of(&refused),
            kernel_logs(&binder) == before,
            observed(&fixture, ENI_BDF).0,
            fs::read_to_string(&path).ok() == Some(replacement),
        );
        drop(held);
        let released = binder.release_digested(&[], Some(&replaced)).0;
        let released = released.map_err(|error| format!("{error:?}"));
        seen.push((earlier, refusal, released, path.exists()));
        let refusal = (
            record_changed(&binder.state_dir),
            true,
            Some("vfio-pci".to_owned()),
            true,
        );
        wanted.push((
            earlier,
            refusal,
            Ok::<_, String>((outcome, replaced)),
            false,
        ));
    }
    assert_eq!(
        seen, wanted,
        "(the replacement is of an earlier boot, (result of the release given the bound record's digest, kernel logs unchanged, ENI driver, the replacement stands), result of the release given the replacement's digest, a record stands)"
    );
}

/// A release that is given an expected digest answers `VfioInUse` for the record of that digest alone. While
/// a process holds the ENI's VFIO group, a release given another digest returns `RecordChanged` with no
/// group opened, and a release given the record's own digest returns `VfioInUse`; once the group is free,
/// that call restores the ENI and returns the digest. A release that ignores the expected digest, or that
/// reports a record of another digest as `VfioInUse`, returns `VfioInUse` for the first call.
#[test]
fn a_held_group_refuses_a_release_as_in_use_only_for_the_record_of_the_expected_sha256() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, None, &FakeMetadata::new()).unwrap();
    let (_, recorded) = Mappings::read_digested(&mappings_path(&binder.state_dir)).unwrap();
    let group = format!("vfio/noiommu-{}", group_of(ENI_BDF));
    let group_file = fixture.host.dev.join(group);
    fixture.hold(&group_file);
    let before = kernel_logs(&binder);
    let other = binder.release_digested(&[], Some(EARLIER_RECORD_SHA256)).0;
    assert_eq!(
        (refusal_of(&other), kernel_logs(&binder) == before),
        (record_changed(&binder.state_dir), true),
        "(result, kernel logs unchanged): a release given another record's digest"
    );
    let own = binder.release_digested(&[], Some(&recorded)).0;
    assert!(matches!(own, Err(BindError::VfioInUse)), "{own:?}");
    assert_eq!(
        observed(&fixture, ENI_BDF).0.as_deref(),
        Some("vfio-pci"),
        "both refusals keep the binding"
    );
    fixture.unhold(&group_file);
    let released = binder.release_digested(&[], Some(&recorded)).0;
    assert_eq!(
        released.map_err(|error| format!("{error:?}")),
        Ok((Released::Restored, recorded))
    );
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
}

#[test]
fn a_bind_over_a_cut_staging_record_refuses_naming_it_keeps_it_and_reports_it() {
    let fixture = Fixture::new(4096);
    let staged = fixture.state_dir().join("mappings.tmp");
    fs::write(&staged, b"format=4\ninstance=cut").unwrap();
    let binder = new_binder(&fixture);
    let manifest = Fixture::manifest_of(&binder.host);
    let request = BindRequest {
        device: Some(DeviceRequest::ebs(VOLUME)),
        eni: None,
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    };
    let (bound, kept) = binder.bind_kept(&request);
    let Err(BindError::Step {
        step: "mappings",
        error: Some(error),
        ..
    }) = &bound
    else {
        panic!("the bind refuses at its record: {bound:?}");
    };
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists, "{error}");
    assert!(error.to_string().contains("\"mappings.tmp\""), "{error}");
    let kept: Vec<String> = kept.iter().map(ToString::to_string).collect();
    assert_eq!(
        kept,
        ["kept the staging entry \"mappings.tmp\": bytes its record's proof refuses"]
    );
    assert_eq!(fs::read(&staged).unwrap(), b"format=4\ninstance=cut");
    assert!(!mappings_path(&fixture.state_dir()).exists());
    assert!(untouched(&binder), "{:?}", binder.kernel.writes.borrow());
}

#[test]
fn a_release_by_the_build_that_wrote_the_record_keeps_each_entry_the_guard_s_listings_and_moves_keep()
 {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_beside(&binder, (true, false), &[]).expect("premise: the bind this build wrote");
    let dir = fixture.state_dir();
    let digest = "ab".repeat(32);
    let earlier = b"format=3\ninstance=i-0123456789abcdef0\n".to_vec();
    let cut = b"format=4\ninstance=cut".to_vec();
    let kept: Vec<(String, Vec<u8>)> = vec![
        ("mappings.tmp.legacy".to_owned(), earlier.clone()),
        ("authority.tmp.legacy".to_owned(), earlier.clone()),
        (
            format!("authority-refused-{digest}.tmp.legacy"),
            earlier.clone(),
        ),
        (
            format!("authority-unconfirmed-{digest}.tmp.legacy"),
            earlier.clone(),
        ),
        ("mappings.tmp".to_owned(), cut),
    ];
    for (name, bytes) in &kept {
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let own = dir.join("authority.tmp");
    fs::write(&own, b"").unwrap();
    fs::set_permissions(&own, fs::Permissions::from_mode(0o600)).unwrap();
    let (released, reported) = binder.release_kept(&[]);
    assert_eq!(released.ok(), Some(Released::Restored));
    let mut reported: Vec<String> = reported.iter().map(ToString::to_string).collect();
    reported.sort();
    assert_eq!(
        reported,
        [
            "kept the staging entry \"mappings.tmp\": bytes its record's proof refuses".to_owned(),
            format!(
                "removed the staging entry \"authority.tmp\": a file of user {} with one name, empty",
                euid()
            )
        ]
    );
    assert!(
        !mappings_path(&dir).exists(),
        "the release removes its record"
    );
    assert!(
        !own.exists(),
        "the sweep removes the build's own empty staging file"
    );
    for (name, bytes) in &kept {
        assert_eq!(&fs::read(dir.join(name)).unwrap(), bytes, "{name}");
    }
    let mut names = entries(&dir);
    names.retain(|name| name != "bind.lock" && name != "kestrike-bind");
    let mut expected: Vec<String> = kept.iter().map(|(name, _)| name.clone()).collect();
    expected.sort();
    assert_eq!(names, expected);
}

#[test]
fn a_bind_by_this_build_behind_the_move_keeps_each_legacy_entry_byte_for_byte_and_reports_none() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new(4096);
    let dir = fixture.state_dir();
    let digest = "ab".repeat(32);
    let whole = b"format=3\ninstance=i-0123456789abcdef0\n".to_vec();
    let kept: Vec<(String, Vec<u8>)> = vec![
        ("mappings.tmp.legacy".to_owned(), whole.clone()),
        (
            "mappings.tmp.2.legacy".to_owned(),
            b"format=3\ninstance=cut".to_vec(),
        ),
        ("authority.tmp.legacy".to_owned(), Vec::new()),
        (
            format!("authority-refused-{digest}.tmp.legacy"),
            whole.clone(),
        ),
        (format!("authority-unconfirmed-{digest}.tmp.legacy"), whole),
    ];
    for (name, bytes) in &kept {
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let binder = new_binder(&fixture);
    let manifest = Fixture::manifest_of(&binder.host);
    let request = BindRequest {
        device: Some(DeviceRequest::ebs(VOLUME)),
        eni: None,
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    };
    let (bound, reported) = binder.bind_kept(&request);
    let bound = bound.expect("the bind behind the move");
    assert_eq!(bound.boot, BOOT);
    let reported: Vec<String> = reported.iter().map(ToString::to_string).collect();
    assert_eq!(reported, [""; 0], "the bind's sweep names no entry");
    for (name, bytes) in &kept {
        assert_eq!(&fs::read(dir.join(name)).unwrap(), bytes, "{name}");
    }
    let mut names = entries(&dir);
    names.retain(|name| name != "bind.lock" && name != "kestrike-bind");
    let mut expected: Vec<String> = kept.iter().map(|(name, _)| name.clone()).collect();
    expected.push("mappings".to_owned());
    expected.sort();
    assert_eq!(names, expected);
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("vfio-pci"));
}

#[test]
fn a_release_by_this_build_removes_a_format_3_file_at_the_mappings_staging_name_and_reports_its_removal()
 {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_beside(&binder, (true, false), &[]).expect("premise: the bind this build wrote");
    let dir = fixture.state_dir();
    let earlier = b"format=3\ninstance=i-0123456789abcdef0\n";
    let (staged, moved) = (dir.join("mappings.tmp"), dir.join("mappings.tmp.legacy"));
    for path in [&staged, &moved] {
        fs::write(path, earlier).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let (released, reported) = binder.release_kept(&[]);
    assert_eq!(released.ok(), Some(Released::Restored));
    let reported: Vec<String> = reported.iter().map(ToString::to_string).collect();
    assert_eq!(
        reported,
        [format!(
            "removed the staging entry \"mappings.tmp\": a file of user {} with one name, {} bytes that its \
             record's proof accepts",
            euid(),
            earlier.len()
        )],
        "the removal reports its entry"
    );
    assert!(
        fs::symlink_metadata(&staged).is_err(),
        "the sweep removes the format 3 file at the staging name"
    );
    assert_eq!(
        fs::read(&moved).unwrap(),
        earlier,
        "the same bytes under a .legacy name stay"
    );
    let mut names = entries(&dir);
    names.retain(|name| name != "bind.lock" && name != "kestrike-bind");
    assert_eq!(names, ["mappings.tmp.legacy"]);
}

pub(super) const LATER_BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000002";

fn boot_id(fixture: &Fixture, boot: &str) {
    fixture.file("proc/sys/kernel/random/boot_id", &format!("{boot}\n"));
}

pub(super) fn bind_beside(
    binder: &Binder<FakeKernel>,
    (volume, eni): (bool, bool),
    others: &[std::path::PathBuf],
) -> Result<Mappings, BindError> {
    let metadata = FakeMetadata::new();
    let manifest = Fixture::manifest_of(&binder.host);
    binder.bind(&request(volume, eni, &metadata, &manifest, others))
}

fn stale(binder: &Binder<FakeKernel>, devices: (bool, bool)) -> Vec<u8> {
    bind_beside(binder, devices, &[]).expect("premise: the bind of the earlier boot");
    let record = fs::read(mappings_path(&binder.state_dir)).unwrap();
    binder.release(&[]).expect("premise: the devices back");
    put_back(binder, &record);
    record
}

pub(super) fn put_back(binder: &Binder<FakeKernel>, record: &[u8]) {
    use std::os::unix::fs::PermissionsExt;
    let path = mappings_path(&binder.state_dir);
    fs::write(&path, record).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
}

pub(super) fn rebooted(
    fixture: &Fixture,
    binder: &Binder<FakeKernel>,
    devices: (bool, bool),
) -> Vec<u8> {
    let record = stale(binder, devices);
    boot_id(fixture, LATER_BOOT);
    record
}

pub(super) fn rewritten(binder: &Binder<FakeKernel>, change: impl FnOnce(&mut Mappings)) {
    let path = mappings_path(&binder.state_dir);
    let mut record = Mappings::read(&path).unwrap();
    change(&mut record);
    fs::remove_file(&path).unwrap();
    record.write(&path).unwrap();
}

fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[derive(Debug, PartialEq, Eq)]
enum Ended {
    Released(Released),
    Kept(EarlierBoot),
    Instance,
    Version,
    OtherVersion(u32, u32),
    OtherOwner(String, std::path::PathBuf, OtherRecord),
    Locked,
    Other(String),
}

fn ended(result: Result<Released, BindError>) -> Ended {
    match result {
        Ok(released) => Ended::Released(released),
        Err(BindError::EarlierBoot(kept)) => Ended::Kept(kept),
        Err(BindError::Mappings(MappingsError::Instance)) => Ended::Instance,
        Err(BindError::Mappings(MappingsError::Version)) => Ended::Version,
        Err(BindError::Mappings(MappingsError::OtherVersion { record, build })) => {
            Ended::OtherVersion(record, build)
        }
        Err(BindError::OtherOwner {
            bdf,
            state_dir,
            record,
        }) => Ended::OtherOwner(bdf, state_dir, record),
        Err(BindError::Lock(error)) if error.kind() == io::ErrorKind::WouldBlock => Ended::Locked,
        Err(other) => Ended::Other(format!("{other:?}")),
    }
}

fn cleared() -> Ended {
    let boot = BOOT.to_owned();
    Ended::Released(Released::Cleared { boot })
}

fn kept_device(
    bdf: &str,
    kernel: &'static str,
    pci: Option<(u16, u16)>,
    driver: Option<Option<&str>>,
) -> Ended {
    Ended::Kept(EarlierBoot::Device {
        bdf: bdf.to_owned(),
        kernel,
        recorded: kernel.to_owned(),
        pci,
        driver: driver.map(|driver| driver.map(str::to_owned)),
    })
}

const EBS_PAIR: (u16, u16) = (0x1d0f, 0x8061);
const ENA_PAIR: (u16, u16) = (0x1d0f, 0xec20);

#[test]
fn a_release_clears_the_record_of_an_earlier_boot_and_a_bind_into_the_directory_then_binds() {
    for devices in [(true, false), (false, true), (true, true)] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        rebooted(&fixture, &binder, devices);
        let store = binder.state_dir.join("soak-store");
        fs::create_dir(&store).unwrap();
        fs::write(store.join("shard"), b"the soak's shard record").unwrap();
        let refused = bind_beside(&binder, devices, &[]);
        assert!(
            matches!(refused, Err(BindError::AlreadyBound { .. })),
            "{devices:?}, premise: the bind refuses over the record: {refused:?}"
        );
        let state = || {
            (
                kernel_logs(&binder),
                [BDF, ENI_BDF].map(|bdf| observed(&fixture, bdf)),
                snapshot(&fixture.host.sys.join("class/net")),
                snapshot(&fixture.root.join("neigh")),
                snapshot(&store),
            )
        };
        let before = state();
        assert_eq!(ended(binder.release_kept(&[]).0), cleared(), "{devices:?}");
        assert_eq!(
            state(),
            before,
            "{devices:?}: the clear leaves the kernel's logs, the drivers and overrides, the network files and \
             the soak store as they were"
        );
        assert_eq!(
            entries(&binder.state_dir),
            ["bind.lock", "kestrike-bind", "soak-store"],
            "{devices:?}: the record alone is gone, beside the fixture's device locks"
        );
        let again = binder.release_kept(&[]).0;
        assert!(
            matches!(&again, Err(BindError::Mappings(MappingsError::Io(error)))
                if error.kind() == io::ErrorKind::NotFound),
            "{devices:?}: a second release finds no record: {again:?}"
        );
        let bound = bind_beside(&binder, devices, &[]).unwrap();
        assert_eq!(bound.boot, LATER_BOOT, "{devices:?}");
        assert_eq!(
            ended(binder.release_kept(&[]).0),
            Ended::Released(Released::Restored),
            "{devices:?}: a release of this boot's record restores"
        );
        assert_eq!(snapshot(&store), before.4, "{devices:?}");
    }
}

type Fault = fn(&Fixture, &Binder<FakeKernel>);

#[test]
fn a_release_keeps_the_record_of_an_earlier_boot_byte_for_byte_where_a_condition_of_the_clear_fails()
 {
    fn boot(boot: String) -> impl FnOnce(&mut Mappings) {
        move |record| record.boot = boot
    }
    fn nvme(record: &mut Mappings) -> &mut super::mappings::NvmeBinding {
        record.nvme.as_mut().unwrap()
    }
    fn device_id(fixture: &Fixture, bdf: &str, id: &str) {
        fixture.file(&format!("sys/bus/pci/devices/{bdf}/device"), id);
    }
    let rows: Vec<(&str, Fault, Ended)> = vec![
        (
            "another instance",
            |_, binder| {
                rewritten(binder, |record| {
                    record.instance = "i-0fffffffffffffff0".into()
                })
            },
            Ended::Instance,
        ),
        (
            "another format",
            |_, binder| {
                let path = mappings_path(&binder.state_dir);
                let text = fs::read_to_string(&path).unwrap();
                fs::write(&path, text.replacen("format=", "format=9", 1)).unwrap();
            },
            Ended::OtherVersion(
                format!("9{}", super::MAPPINGS_VERSION).parse().unwrap(),
                super::MAPPINGS_VERSION,
            ),
        ),
        (
            "a format line that names no number",
            |_, binder| {
                let path = mappings_path(&binder.state_dir);
                let text = fs::read_to_string(&path).unwrap();
                fs::write(&path, text.replacen("format=", "format=x", 1)).unwrap();
            },
            Ended::Version,
        ),
        (
            "a recorded boot ID in capitals",
            |_, binder| rewritten(binder, boot(BOOT.to_uppercase())),
            Ended::Kept(EarlierBoot::BootId),
        ),
        (
            "a recorded boot ID one digit short",
            |_, binder| rewritten(binder, boot(BOOT[1..].to_owned())),
            Ended::Kept(EarlierBoot::BootId),
        ),
        (
            "a recorded boot ID of six groups",
            |_, binder| rewritten(binder, boot(format!("{BOOT}-0001"))),
            Ended::Kept(EarlierBoot::BootId),
        ),
        (
            "a recorded boot ID with a digit outside hexadecimal",
            |_, binder| rewritten(binder, boot(BOOT.replacen('6', "g", 1))),
            Ended::Kept(EarlierBoot::BootId),
        ),
        (
            "a recorded boot ID of 36 characters with its first hyphen one place early",
            |_, binder| {
                rewritten(
                    binder,
                    boot("6f2a9a1-c0000-4000-8000-000000000001".to_owned()),
                )
            },
            Ended::Kept(EarlierBoot::BootId),
        ),
        (
            "a recorded boot ID of 36 characters with its second hyphen one place early",
            |_, binder| {
                rewritten(
                    binder,
                    boot("6f2a9a1c-000-04000-8000-000000000001".to_owned()),
                )
            },
            Ended::Kept(EarlierBoot::BootId),
        ),
        (
            "a recorded boot ID of 36 characters with its third hyphen one place early",
            |_, binder| {
                rewritten(
                    binder,
                    boot("6f2a9a1c-0000-400-08000-000000000001".to_owned()),
                )
            },
            Ended::Kept(EarlierBoot::BootId),
        ),
        (
            "a recorded boot ID of four groups",
            |_, binder| rewritten(binder, boot("6f2a9a1c-0000-4000-8000".to_owned())),
            Ended::Kept(EarlierBoot::BootId),
        ),
        (
            "a recorded boot ID whose last group is one digit too long",
            |_, binder| rewritten(binder, boot(format!("{BOOT}0"))),
            Ended::Kept(EarlierBoot::BootId),
        ),
        (
            "a host boot ID of another form",
            |fixture, _| boot_id(fixture, "another-boot"),
            Ended::Kept(EarlierBoot::BootId),
        ),
        (
            "a host boot ID of 36 characters with its first hyphen one place early",
            |fixture, _| boot_id(fixture, "6f2a9a1-c0000-4000-8000-00000000000e"),
            Ended::Kept(EarlierBoot::BootId),
        ),
        (
            "the controller off its recorded address",
            |fixture, _| {
                let (at, moved) = (fixture.host.pci(BDF), fixture.host.pci("0000:00:1e.0"));
                fs::rename(at, moved).unwrap();
            },
            kept_device(BDF, "nvme", None, Some(None)),
        ),
        (
            "another device at the controller's address",
            |fixture, _| device_id(fixture, BDF, "0xcd01\n"),
            kept_device(BDF, "nvme", Some((0x1d0f, 0xcd01)), Some(Some("nvme"))),
        ),
        (
            "a recorded kind whose rows lack the recorded pair",
            |_, binder| rewritten(binder, |record| nvme(record).kind = DeviceKind::Nvme),
            kept_device(BDF, "nvme", Some(EBS_PAIR), Some(Some("nvme"))),
        ),
        (
            "another pair of the recorded kind's rows than the recorded one at the controller's address",
            |fixture, binder| {
                rewritten(binder, |record| nvme(record).kind = DeviceKind::Hdd);
                device_id(fixture, BDF, "0xcd02\n");
            },
            kept_device(BDF, "nvme", Some((0x1d0f, 0xcd02)), Some(Some("nvme"))),
        ),
        (
            "the controller on vfio-pci again",
            |fixture, _| rebind(&fixture.host, BDF, "vfio-pci"),
            kept_device(BDF, "nvme", Some(EBS_PAIR), Some(Some("vfio-pci"))),
        ),
        (
            "the controller on no driver",
            |fixture, _| fs::remove_file(fixture.host.pci(BDF).join("driver")).unwrap(),
            kept_device(BDF, "nvme", Some(EBS_PAIR), Some(None)),
        ),
        (
            "the controller on a third driver",
            |fixture, _| rebind(&fixture.host, BDF, "pci-stub"),
            kept_device(BDF, "nvme", Some(EBS_PAIR), Some(Some("pci-stub"))),
        ),
        (
            "the controller's vendor ID unread",
            |fixture, _| fs::remove_file(fixture.host.pci(BDF).join("vendor")).unwrap(),
            kept_device(BDF, "nvme", None, Some(Some("nvme"))),
        ),
        (
            "the controller's driver link unread",
            |fixture, _| {
                let link = fixture.host.pci(BDF).join("driver");
                fs::remove_file(&link).unwrap();
                fs::write(&link, "").unwrap();
            },
            kept_device(BDF, "nvme", Some(EBS_PAIR), None),
        ),
        (
            "another original driver in the record",
            |_, binder| {
                rewritten(binder, |record| {
                    nvme(record).original_driver = "vfio-pci".into()
                })
            },
            Ended::Kept(EarlierBoot::Device {
                bdf: BDF.to_owned(),
                kernel: "nvme",
                recorded: "vfio-pci".to_owned(),
                pci: Some(EBS_PAIR),
                driver: Some(Some("nvme".to_owned())),
            }),
        ),
        (
            "the ENI on vfio-pci again",
            |fixture, _| rebind(&fixture.host, ENI_BDF, "vfio-pci"),
            kept_device(ENI_BDF, "ena", Some(ENA_PAIR), Some(Some("vfio-pci"))),
        ),
        (
            "another device at the ENI's address",
            |fixture, _| device_id(fixture, ENI_BDF, "0x8061\n"),
            kept_device(ENI_BDF, "ena", Some(EBS_PAIR), Some(Some("ena"))),
        ),
    ];
    for (name, fault, expected) in rows {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        rebooted(&fixture, &binder, (true, true));
        fault(&fixture, &binder);
        let record = mappings_path(&binder.state_dir);
        aged(&record);
        let state = || {
            (
                kernel_logs(&binder),
                [BDF, ENI_BDF].map(|bdf| observed(&fixture, bdf)),
                snapshot(&binder.state_dir),
                standing(&record),
            )
        };
        let before = state();
        assert_eq!(ended(binder.release_kept(&[]).0), expected, "{name}");
        assert_eq!(
            state(),
            before,
            "{name}: the kernel's logs, the drivers and overrides, every file of the state directory, and \
             the record's entry, time and bytes"
        );
    }
}

#[test]
fn a_clear_takes_the_locks_and_consults_the_other_owners_ahead_of_its_device_checks() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let record = rebooted(&fixture, &binder, (true, false));
    let held = super::fixture::acquired_once_free(&binder.state_dir).unwrap();
    assert_eq!(
        ended(binder.release_kept(&[]).0),
        Ended::Locked,
        "under the state directory's lock"
    );
    drop(held);
    let held = fixture.lock_device(BDF);
    assert_eq!(
        ended(binder.release_kept(&[]).0),
        Ended::Locked,
        "under the controller's lock"
    );
    drop(held);
    let other = Binder {
        state_dir: fixture.root.join("owner-b"),
        ..new_binder(&fixture)
    };
    owner_dir(&other.state_dir).unwrap();
    bind_beside(&other, (true, false), &[]).expect("premise: another owner's bind of this boot");
    let state = || {
        (
            kernel_logs(&binder),
            observed(&fixture, BDF),
            snapshot(&other.state_dir),
            fs::read(mappings_path(&binder.state_dir)).unwrap(),
        )
    };
    let before = state();
    assert_eq!(
        before.3, record,
        "the refusals under the locks kept the record"
    );
    let others = [other.state_dir.clone()];
    assert_eq!(
        ended(binder.release_kept(&others).0),
        Ended::OtherOwner(
            BDF.to_owned(),
            other.state_dir.clone(),
            OtherRecord::Running
        ),
        "the other owner's record names the controller at its address"
    );
    assert_eq!(
        ended(binder.release_kept(&[]).0),
        kept_device(BDF, "nvme", Some(EBS_PAIR), Some(Some("vfio-pci"))),
        "with no other owner given, the controller on vfio-pci keeps the record"
    );
    assert_eq!(
        state(),
        before,
        "the kernel's logs, the controller, the other owner's directory and the record"
    );
}

#[test]
fn a_clear_and_the_bind_behind_it_pass_over_another_owner_s_record_of_the_earlier_boot() {
    let fixture = Fixture::new(4096);
    let owner = new_binder(&fixture);
    let client = Binder {
        state_dir: fixture.root.join("client"),
        ..new_binder(&fixture)
    };
    owner_dir(&client.state_dir).unwrap();
    stale(&owner, (true, false));
    stale(&client, (false, true));
    boot_id(&fixture, LATER_BOOT);
    let (beside_owner, beside_client) = ([client.state_dir.clone()], [owner.state_dir.clone()]);
    assert_eq!(ended(owner.release_kept(&beside_owner).0), cleared());
    let bound = bind_beside(&owner, (true, false), &beside_owner).unwrap();
    assert_eq!(bound.boot, LATER_BOOT);
    assert_eq!(ended(client.release_kept(&beside_client).0), cleared());
    let bound = bind_beside(&client, (false, true), &beside_client).unwrap();
    assert_eq!(bound.boot, LATER_BOOT);
}

#[test]
fn a_record_that_a_failed_bind_left_for_a_release_clears_behind_a_reboot() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    binder.kernel.fail.replace(Some("vfio-pci/bind"));
    binder.kernel.ignore.replace(Some("nvme/bind"));
    let failed = bind_beside(&binder, (true, false), &[]);
    assert!(
        matches!(failed, Err(BindError::Unrestored(_))),
        "premise: {failed:?}"
    );
    binder.kernel.ignore.replace(None);
    boot_id(&fixture, LATER_BOOT);
    assert_eq!(
        ended(binder.release_kept(&[]).0),
        kept_device(BDF, "nvme", Some(EBS_PAIR), Some(None)),
        "the controller the failed bind left on no driver keeps the record"
    );
    let driver = fixture.host.sys.join("bus/pci/drivers/nvme");
    symlink(driver, fixture.host.pci(BDF).join("driver")).unwrap();
    assert_eq!(ended(binder.release_kept(&[]).0), cleared());
    assert!(!mappings_path(&binder.state_dir).exists());
}

#[test]
fn a_clear_runs_on_another_kernel_than_the_record_s_manifest_approves() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    stale(&binder, (true, false));
    fixture.file("proc/sys/kernel/osrelease", "6.1.0-later\n");
    let restored = binder.release_kept(&[]).0;
    assert!(
        matches!(restored, Err(BindError::Wc(WcError::Kernel(_)))),
        "premise: a release of this boot's record refuses the kernel: {restored:?}"
    );
    boot_id(&fixture, LATER_BOOT);
    assert_eq!(ended(binder.release_kept(&[]).0), cleared());
}

#[test]
fn a_clear_runs_beside_another_loaded_vfio_module_than_the_record_s_manifest_approves() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    stale(&binder, (true, false));
    fixture.file(
        "sys/module/vfio_pci/srcversion",
        "0000000000000000000000A\n",
    );
    let restored = binder.release_kept(&[]).0;
    assert!(
        matches!(&restored, Err(BindError::Wc(WcError::Loaded(name))) if name == "vfio_pci"),
        "premise: a release of this boot's record refuses the loaded module: {restored:?}"
    );
    let logged = kernel_logs(&binder);
    boot_id(&fixture, LATER_BOOT);
    assert_eq!(ended(binder.release_kept(&[]).0), cleared());
    assert_eq!(kernel_logs(&binder), logged);
    assert!(!mappings_path(&binder.state_dir).exists());
}

#[test]
fn another_owner_s_record_of_a_recorded_device_alone_keeps_the_record_of_an_earlier_boot() {
    let fixture = Fixture::new(4096);
    let owner = new_binder(&fixture);
    let peer = Binder {
        state_dir: fixture.root.join("peer"),
        ..new_binder(&fixture)
    };
    owner_dir(&peer.state_dir).unwrap();
    let record = rebooted(&fixture, &owner, (true, true));
    let peers = stale(&peer, (false, true));
    assert_eq!(
        [BDF, ENI_BDF].map(|bdf| observed(&fixture, bdf).0),
        [Some("nvme".to_owned()), Some("ena".to_owned())],
        "premise: each recorded device is on its kernel driver"
    );
    let beside = [peer.state_dir.clone()];
    assert_eq!(
        ended(owner.release_kept(&beside).0),
        Ended::OtherOwner(
            ENI_BDF.to_owned(),
            peer.state_dir.clone(),
            OtherRecord::Running
        ),
        "the peer's record of the running boot names the ENI at its address"
    );
    assert_eq!(fs::read(mappings_path(&owner.state_dir)).unwrap(), record);
    assert_eq!(fs::read(mappings_path(&peer.state_dir)).unwrap(), peers);
    rewritten(&peer, |record| record.boot = BOOT.to_owned());
    let peers = fs::read(mappings_path(&peer.state_dir)).unwrap();
    assert_eq!(
        ended(owner.release_kept(&beside).0),
        cleared(),
        "the peer's record of the earlier boot names the ENI's ID"
    );
    assert_eq!(fs::read(mappings_path(&peer.state_dir)).unwrap(), peers);
    let bound = bind_beside(&owner, (false, true), &beside);
    assert!(
        matches!(&bound, Err(BindError::OtherOwner { bdf, record: OtherRecord::Named { at, .. }, .. })
            if bdf == ENI_BDF && at == ENI_BDF),
        "a bind of the ENI that the peer's record of the earlier boot names: {bound:?}"
    );
    put_back(&owner, &record);
    let unformed: fn(&mut Mappings) = |record| record.boot = "an-earlier-boot".to_owned();
    let elsewhere: fn(&mut Mappings) = |record| {
        record.boot = BOOT.to_owned();
        record.instance = "i-0fedcba9876543210".to_owned();
    };
    for (change, what) in [
        (unformed, "a boot ID of another form"),
        (elsewhere, "another instance's ID"),
    ] {
        rewritten(&peer, change);
        assert_eq!(
            ended(owner.release_kept(&beside).0),
            Ended::OtherOwner(
                ENI_BDF.to_owned(),
                peer.state_dir.clone(),
                OtherRecord::Other
            ),
            "the peer's record with {what} names the ENI's address"
        );
        assert_eq!(fs::read(mappings_path(&owner.state_dir)).unwrap(), record);
    }
    fs::remove_file(mappings_path(&peer.state_dir)).unwrap();
    assert_eq!(
        ended(owner.release_kept(&beside).0),
        cleared(),
        "control: with the peer's record gone, the same release clears"
    );
    assert!(
        !entries(&owner.state_dir).contains(&"mappings".to_owned()),
        "the cleared record's entry is gone from the owner's directory"
    );
}

#[test]
fn a_patch_that_ends_in_a_carriage_return_fails_the_bind_at_its_record_before_any_driver_write() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let approved = Fixture::manifest_of(&binder.host);
    let modules: String = approved
        .modules
        .iter()
        .map(|module| format!("module={}\n", module.format()))
        .collect();
    let text = format!(
        "kernel={}\nconfig_sha256={}\n{modules}patch=wc-1\r",
        approved.kernel, approved.config_sha256
    );
    let manifest =
        super::wc::WcManifest::parse(&text).expect("premise: the parser takes the manifest");
    assert_eq!(
        manifest.patch, "wc-1\r",
        "premise: the value keeps its carriage return"
    );
    let request = BindRequest {
        device: Some(DeviceRequest::ebs(VOLUME)),
        eni: None,
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    };
    let refused = binder.bind(&request).unwrap_err();
    let BindError::Step {
        step: "mappings",
        error: Some(error),
        ..
    } = &refused
    else {
        panic!("the bind refuses at its record: {refused}");
    };
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{error}");
    assert!(untouched(&binder), "{:?}", binder.kernel.writes.borrow());
    for name in ["mappings", "mappings.tmp"] {
        let found = fs::symlink_metadata(fixture.state_dir().join(name));
        assert_eq!(
            found.map(drop).map_err(|error| error.kind()),
            Err(io::ErrorKind::NotFound),
            "{name}"
        );
    }
}

#[test]
fn make_state_dir_makes_the_last_component_alone_under_a_parent_that_stands() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = private_scratch("make-state-dir");
    let (root, owner) = (scratch.path().to_owned(), euid());
    let made = root.join("made");
    let first = super::binder::make_state_dir(&made, owner).map_err(|error| error.kind());
    let mode = fs::metadata(&made).map(|meta| meta.permissions().mode() & 0o7777);
    fs::write(made.join("kept"), b"kept").unwrap();
    let again = super::binder::make_state_dir(&made, owner).map_err(|error| error.kind());
    let kept = fs::read(made.join("kept")).ok();
    let below = root.join("absent").join("state");
    let refused = super::binder::make_state_dir(&below, owner);
    let named = refused
        .as_ref()
        .err()
        .and_then(super::binder::StateDirRefusal::of)
        .map(|refusal| refusal.path().to_owned());
    let above_made = root.join("absent").exists();
    let file = root.join("file");
    fs::write(&file, b"").unwrap();
    let over_a_file = super::binder::make_state_dir(&file, owner).map_err(|error| error.kind());
    assert_eq!(
        (first, mode.ok(), again, kept.as_deref()),
        (Ok(()), Some(0o700), Ok(()), Some(&b"kept"[..])),
        "(a missing last component, its mode, the same directory again, the file it held)"
    );
    assert_eq!(
        (refused.map_err(|error| error.kind()), named, above_made),
        (
            Err(std::io::ErrorKind::NotFound),
            Some(root.join("absent")),
            false
        ),
        "(a state directory under a missing parent, the path the refusal names, the parent stands afterwards)"
    );
    assert_eq!(over_a_file, Err(std::io::ErrorKind::AlreadyExists));
}

#[test]
fn admit_state_dir_admits_a_directory_that_stands_and_makes_none() {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let scratch = private_scratch("admit-state-dir");
    let (root, owner) = (scratch.path().to_owned(), euid());
    let absent = root.join("absent").join("state");
    let refused = super::binder::admit_state_dir(&absent, owner).map_err(|error| error.kind());
    let made = [absent.exists(), root.join("absent").exists()];
    let stands = root.join("stands");
    fs::DirBuilder::new().mode(0o700).create(&stands).unwrap();
    let admitted = super::binder::admit_state_dir(&stands, owner).map_err(|error| error.kind());
    let entries = fs::read_dir(&stands).unwrap().count();
    let file = root.join("file");
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&file)
        .unwrap();
    let a_file = super::binder::admit_state_dir(&file, owner).map_err(|error| error.kind());
    assert_eq!(
        (refused, made, admitted, entries, a_file),
        (
            Err(std::io::ErrorKind::NotFound),
            [false, false],
            Ok(()),
            0,
            Err(std::io::ErrorKind::AlreadyExists)
        ),
        "(an absent directory, [it, its parent] stands afterwards, a directory that stands, its entries, a \
         regular file of this user at the name)"
    );
}

/// `make_state_dir` makes its one level as an entry of the directory its walk judged and holds. An act behind
/// the hold of the parent, where the kernel's answer for its spelling and the walk's end are held to be one
/// directory, renames the parent away and gives its name to another private directory: a
/// maker that went by the path behind the hold would make the level in the planted directory and answer
/// success. The path leads into the planted directory by then, where no state directory stands, so the call
/// is refused.
#[test]
fn make_state_dir_makes_its_level_below_the_directory_it_judged() {
    use std::os::unix::fs::DirBuilderExt;
    let scratch = private_scratch("make-held-parent");
    let [judged, planted, aside] =
        ["judged", "planted", "aside"].map(|name| scratch.path().join(name));
    for directory in [&judged, &planted] {
        fs::DirBuilder::new().mode(0o700).create(directory).unwrap();
    }
    let swapped = super::replay_control::ahead_of("held", {
        let (judged, aside) = (judged.clone(), aside.clone());
        move || {
            fs::rename(&judged, &aside).unwrap();
            fs::rename(&planted, &judged).unwrap();
        }
    });
    let made = super::binder::make_state_dir(&judged.join("state"), euid());
    drop(swapped);
    assert!(aside.is_dir(), "the premise: the act ran");
    assert_eq!(
        (
            fs::read_dir(&judged).unwrap().count(),
            aside.join("state").is_dir(),
            made.map_err(|error| error.kind()),
        ),
        (0, true, Err(io::ErrorKind::NotFound)),
        "(the entries of the planted directory, which took the judged directory's name; the level made in the \
         judged directory; the call, whose path leads to no state directory by then)"
    );
}

/// `admit_state_dir` reads the kind of the entry its walk ended at. The walk ends at a private regular file,
/// and an act at its end renames the file's parent away and gives its name to a directory that holds a
/// directory under the file's name: an admission that read the kind by the path behind the walk would admit
/// a directory that no walk judged.
#[test]
fn admit_state_dir_reads_the_kind_of_the_entry_it_judged() {
    use std::os::unix::fs::DirBuilderExt;
    let scratch = private_scratch("admit-held-end");
    let [judged, planted, aside] =
        ["judged", "planted", "aside"].map(|name| scratch.path().join(name));
    for directory in [&judged, &planted, &planted.join("state")] {
        fs::DirBuilder::new().mode(0o700).create(directory).unwrap();
    }
    let state = judged.join("state");
    record_at(&state, b"").unwrap();
    let swapped = super::replay_control::ahead_of("walkEnd", {
        let (judged, aside) = (judged.clone(), aside.clone());
        move || {
            fs::rename(&judged, &aside).unwrap();
            fs::rename(&planted, &judged).unwrap();
        }
    });
    let admitted = super::binder::admit_state_dir(&state, euid());
    drop(swapped);
    assert!(
        aside.is_dir() && state.is_dir(),
        "the premise: the act ran, so the path ends at the planted directory"
    );
    assert_eq!(
        admitted.map_err(|error| error.kind()),
        Err(io::ErrorKind::AlreadyExists)
    );
}

type Device = (&'static str, &'static str, &'static str);
const CONTROLLER: Device = (BDF, "0x8061", "nvme");
const ENA: Device = (ENI_BDF, "0xec20", "ena");

fn exchanged(root: &Path, host: &Host, (bdf, device, _): Device, (driver, stated): (&str, &str)) {
    let address = host.pci(bdf);
    fs::rename(&address, root.join("left")).unwrap();
    fs::create_dir(&address).unwrap();
    fs::write(address.join("vendor"), "0x1d0f\n").unwrap();
    fs::write(address.join("device"), format!("{device}\n")).unwrap();
    fs::write(address.join("driver_override"), format!("{stated}\n")).unwrap();
    symlink(
        host.sys.join("bus/pci/drivers").join(driver),
        address.join("driver"),
    )
    .unwrap();
}

type Exchange = fn(&Binder<FakeKernel>, Box<dyn FnOnce()>);
type Replacement = (&'static str, &'static str);
type Row = (
    &'static str,
    Device,
    Option<(Exchange, Replacement)>,
    BindEnd,
);

#[derive(Debug, PartialEq)]
enum BindEnd {
    Bound,
    Exchanged,
    OverrideFailed,
    Changed,
}

fn bind_end(bound: Result<Mappings, BindError>) -> Result<BindEnd, String> {
    let unrestored = match bound {
        Ok(_) => return Ok(BindEnd::Bound),
        Err(BindError::Exchanged { .. }) => return Ok(BindEnd::Exchanged),
        Err(BindError::Unrestored(pair)) => *pair,
        Err(other) => return Err(format!("{other}")),
    };
    match unrestored {
        (
            BindError::Step {
                step: "override",
                error: Some(error),
                ..
            },
            BindError::Changed,
        ) if error.kind() == io::ErrorKind::NotFound => Ok(BindEnd::OverrideFailed),
        (BindError::Changed, BindError::Changed) => Ok(BindEnd::Changed),
        (first, second) => Err(format!("Unrestored(({first}, {second}))")),
    }
}

#[test]
fn a_function_exchanged_at_a_device_s_address_behind_its_last_resolution_gets_no_write_of_the_rollback()
 {
    const AT_THE_COUNT: Exchange = |binder, act| {
        binder.kernel.disk.before_call.replace(Some((0, act)));
    };
    let rows: [Row; 11] = [
        (
            "the controller, no exchange",
            CONTROLLER,
            None,
            BindEnd::Bound,
        ),
        (
            "the controller, ahead of the count",
            CONTROLLER,
            Some((AT_THE_COUNT, ("nvme", "(null)"))),
            BindEnd::Exchanged,
        ),
        (
            "the controller, ahead of the override write",
            CONTROLLER,
            Some((
                |binder, act| {
                    let at = "0000:00:1f.0/driver_override";
                    binder.kernel.before_write.replace(Some((at, act)));
                },
                ("nvme", "(null)"),
            )),
            BindEnd::OverrideFailed,
        ),
        (
            "the controller, between the override write and the unbind, by a function whose \
             override names vfio-pci",
            CONTROLLER,
            Some((
                |binder, act| {
                    binder
                        .kernel
                        .before_write
                        .replace(Some(("nvme/unbind", act)));
                },
                ("nvme", "vfio-pci"),
            )),
            BindEnd::Changed,
        ),
        (
            "the controller, behind the bind write, by a function that stands on vfio-pci with \
             its own user",
            CONTROLLER,
            Some((
                |binder, act| {
                    binder
                        .kernel
                        .after_write
                        .replace(Some(("vfio-pci/bind", act)));
                },
                ("vfio-pci", "vfio-pci"),
            )),
            BindEnd::Changed,
        ),
        (
            "the controller, between the override write and the unbind, by a function with no \
             override",
            CONTROLLER,
            Some((
                |binder, act| {
                    binder
                        .kernel
                        .before_write
                        .replace(Some(("nvme/unbind", act)));
                },
                ("nvme", "(null)"),
            )),
            BindEnd::Changed,
        ),
        (
            "the ENI, between the override write and the unbind, by a function with no override",
            ENA,
            Some((
                |binder, act| {
                    binder
                        .kernel
                        .before_write
                        .replace(Some(("ena/unbind", act)));
                },
                ("ena", "(null)"),
            )),
            BindEnd::Changed,
        ),
        ("the ENI, no exchange", ENA, None, BindEnd::Bound),
        (
            "the ENI, ahead of the override write",
            ENA,
            Some((
                |binder, act| {
                    let at = "0000:00:06.0/driver_override";
                    binder.kernel.before_write.replace(Some((at, act)));
                },
                ("ena", "(null)"),
            )),
            BindEnd::OverrideFailed,
        ),
        (
            "the ENI, between the override write and the unbind, by a function whose override \
             names vfio-pci",
            ENA,
            Some((
                |binder, act| {
                    binder
                        .kernel
                        .before_write
                        .replace(Some(("ena/unbind", act)));
                },
                ("ena", "vfio-pci"),
            )),
            BindEnd::Changed,
        ),
        (
            "the ENI, behind the bind write, by a function that stands on vfio-pci with its own \
             user",
            ENA,
            Some((
                |binder, act| {
                    binder
                        .kernel
                        .after_write
                        .replace(Some(("vfio-pci/bind", act)));
                },
                ("vfio-pci", "vfio-pci"),
            )),
            BindEnd::Changed,
        ),
    ];
    let (mut seen, mut expected) = (Vec::new(), Vec::new());
    for (name, device, exchange, end) in rows {
        let (bdf, _, driver) = device;
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let left = fixture.root.join("left");
        let node = (fixture.host.dev.join("vfio")).join(format!("noiommu-{}", group_of(bdf)));
        if let Some((at, replacement)) = exchange {
            let (root, host, node) = (fixture.root.clone(), fixture.host.clone(), node.clone());
            let act = move || {
                exchanged(&root, &host, device, replacement);
                if replacement.0 == "vfio-pci" {
                    fs::remove_file(&node).unwrap();
                    fs::create_dir(&node).unwrap();
                }
            };
            at(&binder, Box::new(act));
        }
        let bound = bind_end(match driver {
            "nvme" => bind_volume(&binder, VOLUME, ALLOWLISTED),
            _ => bind_eni(&binder, None, &FakeMetadata::new()),
        });
        let writes = binder.kernel.writes.borrow().clone();
        let moves: Vec<&str> = (writes.iter())
            .filter(|(file, _)| file.ends_with("/unbind") || file.ends_with("/bind"))
            .map(|(file, _)| file.rsplit_once("drivers/").unwrap().1)
            .collect();
        let behind_the_override = (writes.iter().skip(1))
            .filter(|(file, _)| file.ends_with("/driver_override"))
            .count();
        let recorded = mappings_path(&fixture.state_dir()).exists();
        let marked = fs::read_to_string(left.join("driver_override")).ok();
        let standing = observed(&fixture, bdf);
        let vfio = Some("vfio-pci".to_owned());
        let kernel_unbind = format!("{driver}/unbind");
        let (moved, record, mark, stands) = match (exchange, &end) {
            (None, _) => (
                vec![kernel_unbind.as_str(), "vfio-pci/bind"],
                true,
                None,
                (vfio.clone(), vfio.clone()),
            ),
            (Some(_), BindEnd::OverrideFailed | BindEnd::Exchanged) => (
                Vec::new(),
                end == BindEnd::OverrideFailed,
                Some("(null)\n"),
                (Some(driver.to_owned()), None),
            ),
            (Some((_, (on, stated))), BindEnd::Changed) if on == driver => (
                vec![kernel_unbind.as_str()],
                true,
                Some("vfio-pci\n"),
                (None, vfio.clone().filter(|_| stated == "vfio-pci")),
            ),
            (Some(_), _) => (
                vec![kernel_unbind.as_str(), "vfio-pci/bind"],
                true,
                Some("vfio-pci\n"),
                (vfio.clone(), vfio.clone()),
            ),
        };
        let moves: Vec<String> = moves.into_iter().map(str::to_owned).collect();
        let moved: Vec<String> = moved.into_iter().map(str::to_owned).collect();
        let unbound = binder.kernel.guarded_unbinds.borrow().len();
        seen.push((
            name,
            bound,
            moves,
            behind_the_override,
            recorded,
            marked,
            standing,
            unbound,
        ));
        expected.push((
            name,
            Ok(end),
            moved,
            0,
            record,
            mark.map(str::to_owned),
            stands,
            0,
        ));
    }
    assert_eq!(
        seen, expected,
        "(the row, the bind, its unbind and bind writes, override writes behind the first, the \
         record, the override of the function that left, the function at the address, unbinds \
         from vfio-pci)"
    );
}

#[test]
fn a_controller_that_leaves_while_the_eni_s_second_check_runs_ends_the_bind_as_changed() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let (root, host) = (fixture.root.clone(), fixture.host.clone());
    let replacement = ("vfio-pci", "vfio-pci");
    let steps: [Step; 2] = [
        ("secondCapture", Box::new(|| ())),
        (
            "secondCapture",
            Box::new(move || exchanged(&root, &host, CONTROLLER, replacement)),
        ),
    ];
    let bound = under(steps.into(), || {
        bind_eni(&binder, Some(VOLUME), &FakeMetadata::new())
    });
    let writes = binder.kernel.writes.borrow().clone();
    let to_the_controller: Vec<&str> = (writes.iter())
        .filter(|(file, value)| value == BDF || file.contains(BDF))
        .map(|(file, _)| file.rsplit_once('/').unwrap().1)
        .collect();
    let vfio = Some("vfio-pci".to_owned());
    assert_eq!(
        (
            bind_end(bound),
            to_the_controller,
            observed(&fixture, BDF),
            observed(&fixture, ENI_BDF),
            mappings_path(&fixture.state_dir()).exists(),
        ),
        (
            Ok(BindEnd::Changed),
            vec!["driver_override", "unbind", "bind"],
            (vfio.clone(), vfio),
            (Some("ena".to_owned()), None),
            true,
        ),
        "(the bind, the writes that name the controller's address, the function at that address, \
         the ENI, the record)"
    );
}

#[test]
fn an_eni_whose_function_left_ahead_of_its_second_check_refuses_as_not_found() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let function = fixture.host.pci(ENI_BDF);
    let steps: [Step; 1] = [(
        "publish",
        Box::new(move || fs::remove_dir_all(&function).unwrap()),
    )];
    let bound = under(steps.into(), || {
        bind_eni(&binder, None, &FakeMetadata::new())
    });
    assert!(
        matches!(bound, Err(BindError::Eni(EniError::NotFound))),
        "{bound:?}"
    );
    assert_eq!(
        (
            untouched(&binder),
            mappings_path(&fixture.state_dir()).exists()
        ),
        (true, false),
        "(no driver write, the record)"
    );
}

#[test]
fn a_make_whose_lookup_of_the_state_directory_answers_eio_is_refused_ahead_of_the_creation() {
    use super::binder::{EIO_AFTER, PathFault, StateDirFault, StateDirRefusal};
    use std::os::unix::fs::DirBuilderExt;
    let scratch = private_scratch("make-unexamined");
    let above = scratch.path().join("above");
    fs::DirBuilder::new().mode(0o700).create(&above).unwrap();
    let made = above.join("made");
    let mut refused = Vec::new();
    for call in 0.. {
        EIO_AFTER.set(Some(call));
        let ready = super::binder::make_state_dir(&made, euid());
        if EIO_AFTER.take().is_some() {
            ready.expect("a run whose every call answers passes");
            break;
        }
        let error = ready.expect_err("a run with a failed call is refused");
        let refusal = StateDirRefusal::of(&error).expect("the error carries its refusal");
        let unread = matches!(
            refusal.fault(),
            StateDirFault::Unexamined(PathFault::Unread, failed) if failed.raw_os_error() == Some(libc::EIO)
        );
        let stands = fs::symlink_metadata(&made).is_ok();
        refused.push((refusal.path().to_owned(), unread, error.to_string(), stands));
        let _ = fs::remove_dir(&made);
    }
    let line = format!(
        "{}: {}",
        made.display(),
        io::Error::from_raw_os_error(libc::EIO)
    );
    let first = refused.iter().find(|(path, ..)| *path == made);
    assert_eq!(
        first,
        Some(&(made.clone(), true, line, false)),
        "(the first refused run that names the state directory: its path, a failed read with EIO, its line, \
         the directory stands behind it) of {refused:?}"
    );
}

/// Rejects a maker of the state directory that asks no sync of the directory's parent: a power cut behind the
/// first bind can then take the directory with every record in it. A directory that stands is synced into
/// its parent as well: a call that made it can have ended ahead of its sync, and a maker that asked no sync
/// there would let the next bind write its record in a directory whose name no sync carried. Each call asks
/// exactly one open and one sync of the parent, over a directory it makes and over one that stands: the
/// steps are compared whole, so a maker that asked a second sync is rejected as well. Where the open or the
/// sync of the parent fails over a standing directory, the call made nothing, so it is refused as a read of
/// the parent that failed, under the parent's path with that error, and the directory stays: a maker that
/// told it as a failed creation would have the bind command print the error alone, with no name of the
/// directory that holds the record. Behind a creation the sync's error is the creation's, under the path of
/// the level, which is taken back.
#[test]
fn a_state_directory_is_synced_into_its_parent_once_where_a_call_makes_it_and_once_where_it_stands()
{
    use super::record_step::{Reached, Scripted, scripted_run};
    let scratch = private_scratch("state-dir-sync");
    let (root, owner) = (scratch.path().to_owned(), euid());
    let steps = |reached: Reached| -> Vec<RecordStep> {
        reached.into_iter().map(|(step, _)| step).collect()
    };
    let synced = [RecordStep::DirectoryOpen, RecordStep::DirectorySync];
    let made = root.join("made");
    let make = || super::binder::make_state_dir(&made, owner).map_err(|error| error.kind());
    let (first, reached) = scripted_run(&[], |_| {}, make);
    assert_eq!((first, steps(reached)), (Ok(()), synced.to_vec()));
    let (again, reached) = scripted_run(&[], |_| {}, make);
    assert_eq!(
        (again, steps(reached)),
        (Ok(()), synced.to_vec()),
        "(a making over the directory that stands, its steps)"
    );

    for failed in [RecordStep::DirectoryOpen, RecordStep::DirectorySync] {
        let (refused, _) = scripted_run(
            &[(failed, Scripted::Errno(libc::EIO))],
            |_| {},
            || super::binder::make_state_dir(&made, owner),
        );
        assert_eq!(
            (refused.map_err(|error| told(&error)), made.is_dir()),
            (Err((root.clone(), "unexamined", Some(libc::EIO))), true),
            "{failed:?}: (a making over the directory that stands whose parent's open or sync fails, the \
             directory stands afterwards)"
        );
    }
    let fails = [(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let unsynced = root.join("unsynced");
    let (refused, _) = scripted_run(
        &fails,
        |_| {},
        || super::binder::make_state_dir(&unsynced, owner),
    );
    assert_eq!(
        (refused.map_err(|error| told(&error)), unsynced.exists()),
        (Err((unsynced.clone(), "create", Some(libc::EIO))), false),
        "(a making whose sync fails behind its creation, the directory stands afterwards)"
    );

    let below = root.join("above").join("below");
    let (levels, reached) = scripted_run(&[], |_| {}, || prepare_state_dir(&below, owner));
    levels.expect("two missing levels");
    assert_eq!(steps(reached), [synced, synced].concat(), "a sync a level");
}

/// Rejects a release that gives a device's lock back, and a next release that answers an absent record with no
/// sync asked, behind an unlink whose directory sync failed: a power cut can then bring the record back beside
/// another owner's record of the device.
#[test]
fn a_release_whose_directory_sync_failed_keeps_its_device_lock_until_a_later_release_s_sync_answers()
 {
    use super::record_step::{Scripted, scripted_run};
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    let locks = fixture.device_locks();
    let taken = || {
        DeviceLock::acquire(&locks, BDF)
            .map(drop)
            .map_err(|error| error.kind())
    };
    let kept = Err(io::ErrorKind::WouldBlock);
    let fails = [(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];

    let (first, _) = scripted_run(&fails, |_| {}, || binder.release(&[]));
    let unlinked = !mappings_path(&fixture.state_dir()).exists();
    let failed = matches!(
        first,
        Err(BindError::Step {
            step: "mappings",
            ..
        })
    );
    assert!(failed && unlinked, "{first:?}, unlinked {unlinked}");
    assert_eq!(taken(), kept, "behind the sync that failed");

    let (second, _) = scripted_run(&fails, |_| {}, || binder.release_found(&[]).0);
    assert!(
        matches!(&second, Err(BindError::Mappings(MappingsError::Io(error)))
            if error.kind() != io::ErrorKind::NotFound),
        "an absent record behind a sync that failed is no release: {second:?}"
    );
    assert_eq!(taken(), kept, "behind the second sync that failed");

    let (third, reached) = scripted_run(&[], |_| {}, || binder.release_found(&[]).0);
    let asked: Vec<RecordStep> = reached.into_iter().map(|(step, _)| step).collect();
    assert!(matches!(third, Ok(None)), "{third:?}");
    assert!(
        asked.ends_with(&[RecordStep::DirectoryOpen, RecordStep::DirectorySync]),
        "{asked:?}"
    );
    let freed = super::fixture::device_acquired_once_free(&locks, BDF);
    assert_eq!(
        freed.map(drop).map_err(|error| error.kind()),
        Ok(()),
        "behind the sync that answered"
    );
}

/// Rejects a bind that trusts another owner's absent record with no sync of that owner's directory: an unlink
/// there that no sync followed can come back behind a power cut, beside this bind's record of the device.
#[test]
fn a_bind_beside_another_owner_s_absent_record_syncs_that_directory_and_refuses_where_the_sync_fails()
 {
    use super::record_step::{Scripted, scripted_run};
    use std::os::unix::fs::MetadataExt;
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let others = [fixture.root.join("owner-2")];
    fs::create_dir_all(&others[0]).unwrap();
    let other = fs::metadata(&others[0]).unwrap();
    let fails = Scripted::ErrnoOn {
        errno: libc::EIO,
        device: other.dev(),
        inode: other.ino(),
    };
    let fails = [(RecordStep::DirectorySync, fails)];

    let bind = || bind_beside(&binder, (true, false), &others);
    let (refused, reached) = scripted_run(&fails, |_| {}, bind);
    assert!(
        matches!(&refused, Err(BindError::Mappings(MappingsError::Io(error)))
            if error.kind() == io::ErrorKind::Other),
        "an absent record behind a sync that failed admits no bind: {refused:?}"
    );
    assert_eq!(
        reached.last(),
        Some(&(RecordStep::DirectorySync, Some(fails[0].1))),
        "the other directory's sync is the bind's last record step"
    );
    assert!(!mappings_path(&fixture.state_dir()).exists(), "no record");
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("nvme"));

    let (bound, reached) = scripted_run(&[], |_| {}, bind);
    bound.expect("the bind behind the sync that answered");
    let asked: Vec<RecordStep> = reached.into_iter().map(|(step, _)| step).collect();
    let first = |step: RecordStep| asked.iter().position(|asked| *asked == step);
    assert!(
        first(RecordStep::DirectorySync) < first(RecordStep::Create),
        "the other directory's sync stands ahead of the record's first step: {asked:?}"
    );
}

/// Rejects a failed bind whose rollback unlinked its record, failed the directory's sync and gave its device
/// locks back: another owner could then record a device beside a record that a power cut brings back.
#[test]
fn a_bind_s_rollback_whose_directory_sync_failed_keeps_its_device_locks_until_a_release_s_sync_answers()
 {
    use super::record_step::{Scripted, scripted_run};
    let (fixture, metadata) = with_secondary();
    let binder = new_binder(&fixture);
    binder.kernel.fail.replace(Some("ena/unbind=0000:00:06.0"));
    let locks = fixture.device_locks();
    let taken = |bdf: &str| {
        DeviceLock::acquire(&locks, bdf)
            .map(drop)
            .map_err(|error| error.kind())
    };
    let kept = Err(io::ErrorKind::WouldBlock);
    let sync = RecordStep::DirectorySync;
    let fails = [(sync, Scripted::Pass), (sync, Scripted::Errno(libc::EIO))];

    let bind = || bind_eni(&binder, Some(VOLUME), &metadata);
    let (failed, _) = scripted_run(&fails, |_| {}, bind);
    let unlinked = !mappings_path(&fixture.state_dir()).exists();
    let at_mappings = matches!(
        failed,
        Err(BindError::Step {
            step: "mappings",
            ..
        })
    );
    assert!(at_mappings && unlinked, "{failed:?}, unlinked {unlinked}");
    assert_eq!(
        [taken(BDF), taken(ENI_BDF)],
        [kept, kept],
        "behind the removal whose sync failed"
    );

    let released = binder.release_found(&[]).0;
    assert!(matches!(released, Ok(None)), "{released:?}");
    let freed = |bdf: &str| {
        super::fixture::device_acquired_once_free(&locks, bdf)
            .map(drop)
            .map_err(|error| error.kind())
    };
    assert_eq!(
        [freed(BDF), freed(ENI_BDF)],
        [Ok(()), Ok(())],
        "behind the release whose sync answered"
    );
}
