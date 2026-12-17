//! The lab cases: under the lab cfg each lab constructor returns its gate for the qualification of a verified
//! assignment, and each lab item of the kernel crate's lab door does what its documentation states.
//!
//! The cases verify one stored assignment, `assignment.hex` beside this file: the 658 bytes the kernel crate's
//! test build signs under [`KEY`] for its sample assignment with another owner than its instance. The signer
//! compiles in that test build alone, and
//! the kernel crate's case `gates_closed_tests::the_lab_cases_assignment_is_the_one_the_test_build_signs` holds
//! the stored bytes to it, so a change of the assignment format fails that case with the bytes to store.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use kestrike::bind::{DeviceKind, NvmeBinding, OwnerLock};
use kestrike::failover::assignment::{self, AssignmentError, AuthenticatedAssignment};
use kestrike::failover::attachments::{ControlPlane, InstanceId, Unlisted};
use kestrike::failover::reconcile::StandbyGate;
use kestrike::failover::records::VolumeId;
use kestrike::host::lab::{LabListing, LabStop, lab_client, lab_clock};
use kestrike::host::{HostGate, LabQualification};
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

/// The configured listing names its one attachment for its own volume, the same at every call, and lists
/// nothing of another volume.
#[test]
fn the_configured_listing_names_its_one_attachment_for_its_own_volume_alone() {
    let volume = VolumeId::new("vol-0123456789abcdef0").expect("a volume ID");
    let instance = InstanceId::new("i-0123456789abcdef0").expect("an instance ID");
    let mut listing = LabListing::new(volume, instance);
    let listed = Ok(vec!["i-0123456789abcdef0".to_owned()]);
    assert_eq!(listing.attachments(&volume), listed);
    assert_eq!(listing.attachments(&volume), listed);
    let other = VolumeId::new("vol-0a").expect("a volume ID");
    assert_eq!(listing.attachments(&other), Err(Unlisted));
}

/// The file store's lab client refuses a mapping of single reach ahead of the store directory: the mappings
/// of a local NVMe device, which one host reaches, yield no client, and the state directory gains no store.
#[test]
fn the_lab_client_refuses_a_mapping_of_single_reach_ahead_of_the_store_directory() {
    let state = std::env::temp_dir().join(format!("kestrike-owner-lab-{}", std::process::id()));
    // A run that died under the same process ID can have left the directory behind.
    let _ = std::fs::remove_dir_all(&state);
    std::fs::create_dir(&state).expect("a scratch directory");
    let lock = OwnerLock::acquire(&state).expect("the scratch directory's owner lock");
    let local = NvmeBinding {
        volume: "vol-0123456789abcdef0".into(),
        bdf: "0000:00:1f.0".into(),
        nsid: 1,
        sector_size: 4096,
        capacity: 1 << 30,
        original_driver: "nvme".into(),
        original_override: None,
        kind: DeviceKind::Nvme,
        serial: "AWS1F2E3D4C5B6A7980".into(),
        pci: (0x1d0f, 0xcd01),
    };
    let refused = lab_client(&lock, &local).err();
    let stored = state.join(kestrike::soak::STORE_DIR).exists();
    drop(lock);
    std::fs::remove_dir_all(&state).expect("the scratch directory's removal");
    let refused = refused.expect("a mapping of single reach yields no client");
    assert!(
        refused.contains("Instance reach") && refused.contains("shared reach"),
        "{refused}"
    );
    assert!(!stored, "the refusal stands ahead of the store directory");
}

/// The lab stop's flag reads unset behind the install and set once a SIGTERM reached the process, and one
/// guard holds the signal: a second install is refused while the first lives and admitted behind its drop,
/// where it clears the flag. The case holds every use of the guard, since the disposition is the process's.
#[test]
fn the_lab_stop_s_flag_reads_set_behind_a_sigterm_and_one_guard_holds_the_signal() {
    let stop = LabStop::install().expect("the first guard");
    assert!(!stop.flag().load(Ordering::Acquire));
    assert!(LabStop::install().is_err(), "one guard holds the signal");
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
