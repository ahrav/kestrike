//! The lab cases: under the lab cfg each lab constructor returns its gate for the qualification of a verified
//! assignment, and each lab item of the kernel crate's lab door does what its documentation states.
//!
//! The cases verify one stored assignment, `assignment.hex` beside this file: the 658 bytes the kernel crate's
//! test build signs under [`KEY`] for its sample assignment with another owner than its instance. The signer
//! compiles in that test build alone, and
//! the kernel crate's case `gates_closed_tests::the_lab_cases_assignment_is_the_one_the_test_build_signs` holds
//! the stored bytes to it, so a change of the assignment format fails that case with the bytes to store.

use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use kestrike::bind::{DeviceKind, NvmeBinding, OwnerLock};
use kestrike::failover::assignment::{self, AssignmentError, AuthenticatedAssignment};
use kestrike::failover::attachments::{ControlPlane, InstanceId, Unlisted};
use kestrike::failover::bounds::Bounds;
use kestrike::failover::reconcile::StandbyGate;
use kestrike::failover::records::VolumeId;
use kestrike::host::config::{Client, Config, RESERVATION_COMMANDS};
use kestrike::host::duties::Periods;
use kestrike::host::lab::{LabStop, lab_client, lab_clock};
use kestrike::host::{HostGate, LabQualification};
use kestrike::storage::ReservationLimits;
use kestrike::storage::portable::{ClockScale, Trust};

/// The host key the stored assignment's tag verifies under.
const KEY: [u8; 32] = [0x42; 32];

/// The stored assignment's bytes, from its lines of lowercase hexadecimal digits.
fn signed() -> Vec<u8> {
    let digits: Vec<u8> = include_str!("assignment.hex")
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    digits
        .chunks(2)
        .map(|pair| {
            let text = std::str::from_utf8(pair).expect("ASCII digits");
            u8::from_str_radix(text, 16).expect("a byte of two hexadecimal digits")
        })
        .collect()
}

fn verified() -> AuthenticatedAssignment {
    assignment::verify(&signed(), &KEY).expect("the stored assignment verifies under its key")
}

/// The stored assignment names another instance as its owner, so a qualification that took the owner's name
/// fails here.
#[test]
fn a_qualification_names_the_instance_and_the_volume_of_its_verified_assignment() {
    let qualification = LabQualification::new(&verified());
    assert_eq!(
        (qualification.instance(), qualification.volume()),
        ("i-0123456789abcdef0", "vol-0123456789abcdef0")
    );
}

#[test]
fn the_host_gate_s_lab_constructor_returns_a_gate_for_a_qualification() {
    let gate: HostGate = HostGate::lab(&LabQualification::new(&verified()));
    assert_eq!(size_of_val(&gate), 0);
}

#[test]
fn the_standby_gate_s_lab_constructor_returns_a_gate_for_a_qualification() {
    let gate: StandbyGate = StandbyGate::lab(&LabQualification::new(&verified()));
    assert_eq!(size_of_val(&gate), 0);
}

/// A qualification takes a verified assignment alone, and the stored bytes do not verify under another key, so
/// they yield no qualification there.
#[test]
fn the_stored_assignment_under_another_key_verifies_to_no_assignment() {
    assert_eq!(
        assignment::verify(&signed(), &[0x43; 32]).err(),
        Some(AssignmentError::Tag)
    );
}

/// The lab clock reads the fixture's fixed trusted interval, 2023-11-14T22:13:20Z and two milliseconds behind
/// it, and the same on every read: it has no queue to spend and no untrusted form.
#[test]
fn the_lab_clock_reads_the_same_trusted_interval_twice() {
    let mut clock = lab_clock();
    let first = clock.read();
    assert_eq!(
        (first.earliest, first.latest, first.trust),
        (
            1_700_000_000_000_000_000,
            1_700_000_000_002_000_000,
            Trust::Trusted
        )
    );
    assert_eq!(clock.read(), first);
    assert_eq!(clock.scale(), ClockScale::UtcSmeared);
    assert_eq!(
        lab_clock().read(),
        first,
        "a second provider reads the same"
    );
}

/// A configuration whose constructors accepted its values, with `attachment` as its own attachment's
/// instance. No case opens a path it names.
fn configured(attachment: &str) -> Config {
    let limits = ReservationLimits::new(8, RESERVATION_COMMANDS, 100_000, 200_000);
    let bounds = Bounds::new(8, 3, 10_000_000, 100_000, 90_000, 1_000).expect("the bounds");
    let periods = Periods::new(&bounds, 50_000, 1_000_000, (5_000, 6_000)).expect("the periods");
    Config {
        state: "/var/lib/kestrike".into(),
        keys: "/var/lib/kestrike/principals.1".into(),
        endpoint: 7,
        port: 4000,
        clients: vec![Client {
            principal: 11,
            address: "10.0.0.11:4100".parse().expect("an address"),
        }],
        put: vec![11],
        hugepages: "/dev/hugepages".into(),
        no_iommu: false,
        limits: limits.expect("the limits"),
        bounds,
        clock_error_us: 1_000,
        periods,
        volume_bytes: 1 << 30,
        keys_max: 1024,
        object_bytes: 1 << 20,
        attachment: InstanceId::new(attachment).expect("an instance ID"),
    }
}

/// The configured listing names the configuration's own attachment for its own volume, the same at every
/// call, and lists nothing of another volume.
#[test]
fn the_configured_listing_names_the_configuration_s_attachment_for_its_own_volume_alone() {
    let volume = VolumeId::new("vol-0123456789abcdef0").expect("a volume ID");
    let mut listing = configured("i-0123456789abcdef0").listing(volume);
    let listed = Ok(vec!["i-0123456789abcdef0".to_owned()]);
    assert_eq!(listing.attachments(&volume), listed);
    assert_eq!(listing.attachments(&volume), listed);
    let other = VolumeId::new("vol-0a").expect("a volume ID");
    assert_eq!(listing.attachments(&other), Err(Unlisted));
    let mut second = configured("i-0fedcba9876543210").listing(volume);
    assert_eq!(
        second.attachments(&volume),
        Ok(vec!["i-0fedcba9876543210".to_owned()]),
        "the listing names the instance its configuration holds"
    );
}

/// A fresh state directory for one row of a case: a 0700 directory of this user under the scratch root of the
/// user's home, which the state-directory rule admits where the temporary directory is open to others.
fn state_dir(row: &str) -> PathBuf {
    let home = std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from);
    let root = home.join(".tmp/kestrike-owner-lab-tests");
    let owner = std::fs::metadata("/proc/self").expect("this process").uid();
    kestrike::bind::prepare_state_dir(&root, owner).expect("the scratch root");
    let state = root.join(format!("{}-{row}", std::process::id()));
    // A run that died under the same process ID can have left the directory behind.
    let _ = std::fs::remove_dir_all(&state);
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&state)
        .expect("a state directory");
    state
}

/// The mappings of a controller of `kind` at the PCI device `device` of Amazon's vendor ID. A record of the
/// EBS controller carries the serial its volume ID names, and one of local storage a stated serial.
fn mapping(kind: DeviceKind, device: u16) -> NvmeBinding {
    let serial = match device {
        0x8061 => "vol0123456789abcdef0",
        _ => "AWS1F2E3D4C5B6A7980",
    };
    NvmeBinding {
        volume: "vol-0123456789abcdef0".into(),
        bdf: "0000:00:1f.0".into(),
        nsid: 1,
        sector_size: 4096,
        capacity: 1 << 30,
        original_driver: "nvme".into(),
        original_override: None,
        kind,
        serial: serial.into(),
        pci: (0x1d0f, device),
    }
}

/// The file store's lab client serves a mapping of shared reach and no other. The mappings of an EBS volume
/// yield a client, and the state directory gains its store with the watermark and no record. A local NVMe
/// device, which one instance reaches, an EBS volume recorded as a disk one attachment reaches, a record
/// whose kind the controller's identity contradicts and one whose kind and identity state no ownership
/// mechanism each yield no client, ahead of the store directory.
#[test]
fn the_lab_client_serves_a_shared_mapping_and_refuses_every_other_ahead_of_the_store_directory() {
    let rows = [
        ("shared", mapping(DeviceKind::Ebs, 0x8061), None),
        (
            "instance",
            mapping(DeviceKind::Nvme, 0xcd01),
            Some("kind nvme on single reach"),
        ),
        (
            "attached",
            mapping(DeviceKind::Hdd, 0x8061),
            Some("kind hdd on single reach"),
        ),
        (
            "contradicted",
            mapping(DeviceKind::Ebs, 0xcd01),
            Some("the driver"),
        ),
        (
            "unowned",
            mapping(DeviceKind::Nvme, 0x8061),
            Some("the driver"),
        ),
    ];
    for (row, nvme, refusal) in rows {
        let state = state_dir(row);
        let lock = OwnerLock::acquire(&state).expect("the state directory's owner lock");
        let client = lab_client(&lock, &nvme).map(drop);
        let store = state.join(kestrike::soak::STORE_DIR);
        let stored: Vec<String> = std::fs::read_dir(&store).map_or_else(
            |_| Vec::new(),
            |entries| {
                entries
                    .map(|entry| {
                        entry
                            .expect("an entry")
                            .file_name()
                            .into_string()
                            .expect("a name")
                    })
                    .collect()
            },
        );
        let existed = store.exists();
        drop(lock);
        std::fs::remove_dir_all(&state).expect("the state directory's removal");
        match refusal {
            None => {
                assert_eq!(client, Ok(()), "{row}");
                assert_eq!(stored, ["watermark"], "{row}: a store with no record");
            }
            Some(text) => {
                let refused = client.expect_err("a mapping of another reach yields no client");
                assert!(refused.contains(text), "{row}: {refused}");
                assert!(
                    !existed,
                    "{row}: the refusal stands ahead of the store directory"
                );
            }
        }
    }
}

/// Whether this process catches SIGTERM: bit 14 of the `SigCgt` line of its status.
fn catches_sigterm() -> bool {
    let status = std::fs::read_to_string("/proc/self/status").expect("this process's status");
    let caught = status.lines().find_map(|line| line.strip_prefix("SigCgt:"));
    let caught = u64::from_str_radix(caught.expect("a SigCgt line").trim(), 16).expect("a mask");
    caught & (1 << 14) != 0
}

/// The lab stop's flag reads unset behind the install and set once a SIGTERM reached the process, and one
/// guard holds the signal: a second install is refused while the first lives and admitted behind its drop,
/// where it clears the flag. The case holds every use of the guard, since the disposition is the process's, and
/// sends its signal only where the process catches it.
#[test]
fn the_lab_stop_s_flag_reads_set_behind_a_sigterm_and_one_guard_holds_the_signal() {
    let stop = LabStop::install().expect("the first guard");
    assert!(!stop.flag().load(Ordering::Acquire));
    let second = LabStop::install()
        .err()
        .expect("one guard holds the signal");
    assert_eq!(
        (second.kind(), second.raw_os_error()),
        (std::io::ErrorKind::Other, None)
    );
    assert!(catches_sigterm(), "the install set no handler for SIGTERM");
    let sent = std::process::Command::new("kill")
        .args(["-TERM", &std::process::id().to_string()])
        .status()
        .expect("the kill command runs");
    assert!(sent.success(), "{sent:?}");
    let bound = Instant::now() + Duration::from_secs(10);
    while !stop.flag().load(Ordering::Acquire) {
        assert!(
            Instant::now() < bound,
            "the handler set no flag in ten seconds"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    drop(stop);
    let next = LabStop::install().expect("a guard behind the first one's drop");
    assert!(
        !next.flag().load(Ordering::Acquire),
        "the install clears the flag"
    );
}
