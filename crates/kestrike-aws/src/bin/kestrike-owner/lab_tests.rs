//! The lab cases: under the lab cfg each lab constructor returns its gate for the qualification of a verified
//! assignment, and each lab item of the kernel crate's lab door does what its documentation states.
//!
//! The cases verify one stored assignment, `assignment.hex` beside this file: the 658 bytes the kernel crate's
//! test build signs under [`KEY`] for its sample assignment with another owner than its instance. The signer
//! is that crate's own, so these cases reach none, and
//! the kernel crate's case `gates_closed_tests::the_lab_cases_assignment_is_the_one_the_test_build_signs` holds
//! the stored bytes to it, so a change of the assignment format fails that case with the bytes to store. The
//! cases of `init` and `reset` drive the lab module's two subcommands over a temporary host: a directory with a
//! configuration, and a state directory with mappings.

use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use kestrike::bind::{
    DeviceKind, Host, Mappings, Metadata, NvmeBinding, OwnerLock, WcManifest, WcModule,
};
use kestrike::failover::assignment::{self, AssignmentError, AuthenticatedAssignment};
use kestrike::failover::attachments::{ControlPlane, InstanceId, Unlisted};
use kestrike::failover::bounds::Bounds;
use kestrike::failover::reconcile::StandbyGate;
use kestrike::failover::records::VolumeId;
use kestrike::host::config::{Client, Config, RESERVATION_COMMANDS};
use kestrike::host::duties::Periods;
use kestrike::host::keys::PrincipalKeys;
use kestrike::host::lab::{LabStop, lab_client, lab_clock};
use kestrike::host::{HostGate, LabQualification};
use kestrike::storage::ReservationLimits;
use kestrike::storage::portable::{ClockScale, Trust};

use super::lab::{DONE, FAILED, Lab, REFUSED};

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

/// The instance the lab host of the `init` and `reset` cases reads as its own, which its mappings name.
const INSTANCE: &str = "i-0123456789abcdef0";

/// A lab host's two directories for one case: one that holds the configuration `owner.conf` and, by its
/// `keys` line, the key file `principals.1`, and a state directory that holds the mappings of an EBS volume
/// bound on [`INSTANCE`]. `keys` replaces the key file's path where a row names another.
fn lab_host(row: &str, keys: Option<&dyn Fn(&Path) -> PathBuf>) -> (PathBuf, PathBuf, PathBuf) {
    let (files, state) = (
        state_dir(&format!("{row}-files")),
        state_dir(&format!("{row}-state")),
    );
    let mappings = Mappings {
        instance: INSTANCE.into(),
        boot: "6f2a9a1c-0000-4000-8000-000000000001".into(),
        wc: WcManifest {
            kernel: "6.1.0-wc".into(),
            config_sha256: "aa".repeat(32),
            patch: "wc-1".into(),
            modules: vec![WcModule {
                name: "vfio_pci".into(),
                file: "/lib/modules/6.1.0-wc/extra/vfio-pci.ko".into(),
                sha256: "bb".repeat(32),
                srcversion: "4C1D2E3F4A5B6C7D8E9F0A1".into(),
            }],
        },
        nvme: Some(mapping(DeviceKind::Ebs, 0x8061)),
        eni: None,
    };
    mappings
        .write(&kestrike::bind::mappings_path(&state))
        .expect("the mappings");
    let keys = keys.map_or_else(|| files.join("principals.1"), |keys| keys(&state));
    let text = format!(
        "format=1\nstate={}\nkeys={}\nendpoint=7\nport=4000\nclient.0=11@10.0.0.11:4100\n\
         client.1=12@10.0.0.12:4101\nput=11;12\nhugepages=/dev/hugepages\nno_iommu=0\n\
         registrant_max=8\nretry_max=3\nwindow_us=10000000\nreport_deadline_us=100000\n\
         report_period_us=90000\nclock_error_us=1000\npreempt_deadline_us=200000\nview_us=50000\n\
         listing_us=1000000\nstore_deadline_us=5000\nlisting_deadline_us=6000\n\
         volume_bytes=1073741824\nkeys_max=1024\nobject_bytes=1048576\nattachment={INSTANCE}\n",
        state.display(),
        keys.display()
    );
    let config = files.join("owner.conf");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&config)
        .expect("the configuration file");
    file.write_all(text.as_bytes()).expect("the configuration");
    (files, state, config)
}

/// Each regular file of `dirs` by path, mode and bytes, in path order, and each other entry by its path.
fn snapshot(dirs: [&Path; 2]) -> Vec<(PathBuf, u32, Vec<u8>)> {
    let mut entries: Vec<_> = dirs
        .iter()
        .flat_map(|dir| std::fs::read_dir(dir).expect("the directory"))
        .map(|entry| {
            let entry = entry.expect("an entry");
            let meta = entry.metadata().expect("the entry's metadata");
            let bytes = match meta.is_file() {
                true => std::fs::read(entry.path()).expect("the file's bytes"),
                false => Vec::new(),
            };
            (entry.path(), meta.mode(), bytes)
        })
        .collect();
    entries.sort();
    entries
}

/// The boot the lab host of the `init` and `reset` cases reads as its own, which its mappings name.
const BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000001";

/// The zone the lab host of the `init` and `reset` cases reads from its metadata.
const ZONE: &str = "lab-1a";

/// A metadata reader that knows the zone's path alone. Its body is the zone with the line's end a service
/// may send, and the read fails where it holds none.
struct Reader(Option<&'static str>);

impl Metadata for Reader {
    fn get(&self, path: &str) -> io::Result<String> {
        match (path, self.0) {
            ("placement/availability-zone", Some(zone)) => Ok(format!("{zone}\n")),
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }
}

/// The status and the text of the two streams of one invocation with `words`, on a host whose instance reads
/// as `instance`, in the boot its mappings were written in.
fn invoked(words: &[&str], instance: Option<&str>) -> (Option<u8>, String, String) {
    invoked_in(words, instance.map(|instance| (instance, BOOT)))
}

/// As [`invoked`], on a host whose instance and boot read as `identity`.
fn invoked_in(words: &[&str], identity: Option<(&str, &str)>) -> (Option<u8>, String, String) {
    invoked_on(words, identity, &Reader(Some(ZONE)))
}

/// As [`invoked_in`], on a host whose metadata reads as `metadata`.
fn invoked_on(
    words: &[&str],
    identity: Option<(&str, &str)>,
    metadata: &dyn Metadata,
) -> (Option<u8>, String, String) {
    let host = Host::system();
    let identity = || identity.map(|(instance, boot)| (instance.to_owned(), boot.to_owned()));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut lab = Lab {
        host: &host,
        identity: &identity,
        metadata,
        out: &mut out,
        err: &mut err,
    };
    let status = lab.invoked(words.iter().map(OsString::from));
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("text");
    (status, text(out), text(err))
}

/// `init` in a temporary state directory writes the principal key file, the host key and the assignment, each
/// closed to group and others. The key source loads the key file for the configuration's clients, and the
/// owner lock verifies the assignment, whose qualification names this host's instance and the volume of its
/// mappings, and which names the zone the host's metadata reports. A second `init` keeps all three and
/// changes no byte of either directory.
#[test]
fn init_writes_files_the_loaders_accept_and_a_second_init_changes_no_byte() {
    assert_eq!((DONE, FAILED, REFUSED), (0, 1, 2), "the statuses' table");
    let (files, state, config) = lab_host("init", None);
    let words = ["init", "--config", config.to_str().expect("a path of text")];
    let first = invoked(&words, Some(INSTANCE));
    let wrote =
        "init: the principal key file written, the host key written, the assignment written\n";
    assert_eq!(first, (Some(DONE), wrote.to_owned(), String::new()));
    let loaded = Config::load(&config).expect("the configuration");
    let principals: Vec<u32> = loaded
        .clients
        .iter()
        .map(|client| client.principal)
        .collect();
    PrincipalKeys::load(&loaded.keys, &principals, &loaded.put)
        .expect("the key source loads the key file");
    let lock = OwnerLock::acquire(&state).expect("the owner lock");
    let verified = lock.verified_assignment().expect("the assignment verifies");
    drop(lock);
    let qualification = LabQualification::new(&verified);
    assert_eq!(
        (qualification.instance(), qualification.volume()),
        (INSTANCE, "vol-0123456789abcdef0")
    );
    assert_eq!(&*verified.fields().az, ZONE);
    for path in [
        files.join("principals.1"),
        state.join("host.key"),
        state.join("assignment"),
    ] {
        let mode = std::fs::metadata(&path).expect("the file").mode() & 0o7777;
        assert_eq!(mode, 0o600, "{}", path.display());
    }
    let before = snapshot([&files, &state]);
    let second = invoked(&words, Some(INSTANCE));
    let kept = "init: the principal key file kept, the host key kept, the assignment kept\n";
    assert_eq!(second, (Some(DONE), kept.to_owned(), String::new()));
    assert_eq!(snapshot([&files, &state]), before);
    // A run that finds the host key standing and no assignment signs under the kept key, and its line names
    // each file with its own word.
    std::fs::remove_file(state.join("assignment")).expect("the assignment's removal");
    let third = invoked(&words, Some(INSTANCE));
    let signed = "init: the principal key file kept, the host key kept, the assignment written\n";
    assert_eq!(third, (Some(DONE), signed.to_owned(), String::new()));
    let lock = OwnerLock::acquire(&state).expect("the owner lock");
    lock.verified_assignment()
        .expect("the assignment verifies under the kept host key");
    drop(lock);
    assert_eq!(snapshot([&files, &state]), before);
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// `init` signs the assignment for the zone the host's metadata reports and publishes nothing where that zone
/// cannot be read. A reader that fails, and one whose body is no zone's name, each end `init` with status 1
/// ahead of the owner lock with no byte of either directory changed. A reader that names another zone than
/// the other cases' gives an assignment of that zone. An assignment that stands for another zone than the
/// reader names is refused, since a start's admission refuses it, and is kept as it stands.
#[test]
fn init_signs_for_the_zone_the_metadata_reports_and_publishes_nothing_where_it_cannot_be_read() {
    let (files, state, config) = lab_host("zone", None);
    let words = ["init", "--config", config.to_str().expect("a path of text")];
    let host = Some((INSTANCE, BOOT));
    let unread = "kestrike-owner: init: the host's zone cannot be read\n";
    let before = snapshot([&files, &state]);
    for reader in [Reader(None), Reader(Some("Lab 1a"))] {
        assert_eq!(
            invoked_on(&words, host, &reader),
            (Some(FAILED), String::new(), unread.to_owned())
        );
        assert_eq!(snapshot([&files, &state]), before, "nothing is published");
    }
    // The refusal stands ahead of the lock: under a held lock the line is still the zone's.
    let lock = OwnerLock::acquire(&state).expect("the owner lock");
    assert_eq!(
        invoked_on(&words, host, &Reader(None)),
        (Some(FAILED), String::new(), unread.to_owned())
    );
    drop(lock);
    let wrote =
        "init: the principal key file written, the host key written, the assignment written\n";
    assert_eq!(
        invoked_on(&words, host, &Reader(Some("lab-1b"))),
        (Some(DONE), wrote.to_owned(), String::new())
    );
    let lock = OwnerLock::acquire(&state).expect("the owner lock");
    let verified = lock.verified_assignment().expect("the assignment verifies");
    drop(lock);
    assert_eq!(&*verified.fields().az, "lab-1b");
    let before = snapshot([&files, &state]);
    let (status, out, err) = invoked_on(&words, host, &Reader(Some(ZONE)));
    assert_eq!((status, out.as_str()), (Some(FAILED), ""));
    let refused =
        "the assignment that stands is one no start of this host accepts (Az); it is kept";
    assert!(err.contains(refused), "{err}");
    assert_eq!(snapshot([&files, &state]), before, "the assignment stands");
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// A bad configuration exits 2 before the owner lock is taken, for `init` and for `reset`: a configuration
/// file that is absent, and one whose key file is named as a record's staging name, as an entry of the state
/// directory or as a file of the store directory, which a reset empties. A command line of one of the two
/// words in another form than the usage's exits 2
/// with the usage. Each leaves both directories as they stood, with no lock file. An invocation whose first
/// word is neither word, `run` among them, is left to the binary's refusal and prints nothing.
#[test]
fn a_bad_configuration_or_command_line_exits_2_ahead_of_the_owner_lock() {
    let staged: &dyn Fn(&Path) -> PathBuf = &|state| state.join("host.key.tmp");
    let entry: &dyn Fn(&Path) -> PathBuf = &|state| state.join("assignment");
    let stored: &dyn Fn(&Path) -> PathBuf = &|state| {
        let store = state.join(kestrike::soak::STORE_DIR);
        let mut private = std::fs::DirBuilder::new();
        private
            .mode(0o700)
            .create(&store)
            .expect("the store directory");
        store.join("principals.1")
    };
    // A key file reached through a link of the state directory under a retained record's name, which a reset
    // removes: the link and the directory it names stand as they were behind both commands.
    let linked: &dyn Fn(&Path) -> PathBuf = &|state| {
        let target = state.join("elsewhere");
        let mut private = std::fs::DirBuilder::new();
        private.mode(0o700).create(&target).expect("a directory");
        let link = state.join("authority-refused-0a1b");
        std::os::unix::fs::symlink(&target, &link).expect("a link");
        link.join("principals.1")
    };
    let rows = [
        ("staged", Some(staged), "staging name"),
        (
            "entry",
            Some(entry),
            "an entry of the owner's state directory",
        ),
        ("stored", Some(stored), "at or below the store directory"),
        ("linked", Some(linked), "runs through the link"),
    ];
    for (row, keys, refusal) in rows {
        let (files, state, config) = lab_host(row, keys);
        let before = snapshot([&files, &state]);
        let config = config.to_str().expect("a path of text");
        for command in ["init", "reset"] {
            let (status, out, err) = invoked(&[command, "--config", config], Some(INSTANCE));
            assert_eq!(
                (status, out.as_str()),
                (Some(REFUSED), ""),
                "{row}, {command}: {err}"
            );
            let opening = format!("kestrike-owner: {command}: the configuration is refused: ");
            assert!(
                err.starts_with(&opening) && err.contains(refusal),
                "{row}, {command}: {err}"
            );
            assert_eq!(snapshot([&files, &state]), before, "{row}, {command}");
        }
        for dir in [files, state] {
            std::fs::remove_dir_all(dir).expect("the directory's removal");
        }
    }
    let (files, state, config) = lab_host("absent", None);
    let before = snapshot([&files, &state]);
    let absent = files.join("absent.conf");
    let (config, absent) = (
        config.to_str().expect("text"),
        absent.to_str().expect("text"),
    );
    for command in ["init", "reset"] {
        let (status, out, err) = invoked(&[command, "--config", absent], Some(INSTANCE));
        assert_eq!(
            (status, out.as_str()),
            (Some(REFUSED), ""),
            "{command}: {err}"
        );
        let opening = format!("kestrike-owner: {command}: the configuration is refused: ");
        assert!(err.starts_with(&opening), "{command}: {err}");
        let usage = (
            Some(REFUSED),
            String::new(),
            "kestrike-owner: usage: kestrike-owner init --config FILE\n       kestrike-owner reset --config FILE\n"
                .to_owned(),
        );
        let lines: [&[&str]; 4] = [
            &[command],
            &[command, "--config"],
            &[command, "--state", config],
            &[command, "--config", config, "fresh"],
        ];
        for line in lines {
            assert_eq!(invoked(line, Some(INSTANCE)), usage, "{line:?}");
        }
    }
    let unanswered = (None, String::new(), String::new());
    let run = [
        "run",
        "--config",
        config,
        "--incarnation",
        "1",
        "--ended",
        "none",
    ];
    let lines: [&[&str]; 3] = [&run, &[], &["status"]];
    for line in lines {
        assert_eq!(invoked(line, Some(INSTANCE)), unanswered, "{line:?}");
    }
    assert_eq!(snapshot([&files, &state]), before);
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// `init` on a host whose instance cannot be read fails with status 1 ahead of the owner lock and writes
/// nothing.
#[test]
fn init_on_a_host_whose_instance_cannot_be_read_fails_ahead_of_the_owner_lock() {
    let (files, state, config) = lab_host("unread", None);
    let before = snapshot([&files, &state]);
    let words = ["init", "--config", config.to_str().expect("a path of text")];
    let unread = "kestrike-owner: init: the host's instance cannot be read\n";
    assert_eq!(
        invoked(&words, None),
        (Some(FAILED), String::new(), unread.to_owned())
    );
    assert_eq!(snapshot([&files, &state]), before);
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// `init` on a host whose instance is another than the one its mappings were written on fails with status 1
/// under the lock, with a line that says why and that none of the three files stands. `init` while an owner
/// holds the state directory's lock fails with status 1 and writes nothing, the key file outside the locked
/// directory among what it leaves unwritten.
#[test]
fn init_under_another_instance_or_a_held_lock_fails_with_status_1_and_writes_nothing() {
    let (files, state, config) = lab_host("short", None);
    let words = ["init", "--config", config.to_str().expect("a path of text")];
    let carried = "kestrike-owner: init: the mappings are of another instance than this host; none of the \
                   three files stands\n";
    assert_eq!(
        invoked(&words, Some("i-0fffffffffffffff0")),
        (Some(FAILED), String::new(), carried.to_owned())
    );
    // Mappings of an earlier boot: nothing is signed from them.
    let earlier = "kestrike-owner: init: the mappings are of another boot than this one; none of the three \
                   files stands\n";
    let later = Some((INSTANCE, "6f2a9a1c-0000-4000-8000-000000000002"));
    assert_eq!(
        invoked_in(&words, later),
        (Some(FAILED), String::new(), earlier.to_owned())
    );
    let lock = OwnerLock::acquire(&state).expect("the owner lock");
    let locked = snapshot([&files, &state]);
    let written = [
        files.join("principals.1"),
        state.join("host.key"),
        state.join("assignment"),
    ];
    for path in &written {
        assert!(!path.exists(), "{} is not written", path.display());
    }
    let held = "kestrike-owner: init: refused: the state directory's lock is held\n";
    assert_eq!(
        invoked(&words, Some(INSTANCE)),
        (Some(FAILED), String::new(), held.to_owned())
    );
    assert_eq!(snapshot([&files, &state]), locked);
    drop(lock);
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// `init` over a file that stands and that no start accepts fails with status 1, names the file with the
/// loader's refusal and changes no byte of either directory: a principal key file the key source refuses,
/// and an assignment that does not verify under the host key.
#[test]
fn init_over_a_kept_file_no_start_accepts_fails_with_status_1_and_writes_nothing() {
    let (files, state, config) = lab_host("kept", None);
    let words = ["init", "--config", config.to_str().expect("a path of text")];
    let (status, ..) = invoked(&words, Some(INSTANCE));
    assert_eq!(status, Some(DONE));
    let stand =
        "of the three files these stand: the principal key file, the host key, the assignment";
    let keys = files.join("principals.1");
    let loaded = std::fs::read(&keys).expect("the key file");
    std::fs::write(&keys, b"no key line\n").expect("another key file");
    let before = snapshot([&files, &state]);
    let refused = format!(
        "kestrike-owner: init: the principal key file that stands is one no start loads (Line(1)); it is \
         kept as it stands and nothing is written; {stand}\n"
    );
    assert_eq!(
        invoked(&words, Some(INSTANCE)),
        (Some(FAILED), String::new(), refused)
    );
    assert_eq!(snapshot([&files, &state]), before);
    std::fs::write(&keys, &loaded).expect("the key file again");
    let assignment = state.join("assignment");
    let mut other = std::fs::read(&assignment).expect("the assignment");
    *other.last_mut().expect("an assignment's last byte") ^= 1;
    std::fs::write(&assignment, &other).expect("another assignment");
    let before = snapshot([&files, &state]);
    let (status, out, err) = invoked(&words, Some(INSTANCE));
    assert_eq!((status, out.as_str()), (Some(FAILED), ""), "{err}");
    let opening = "kestrike-owner: init: the assignment that stands is one no start of this host accepts \
                   (Assignment(";
    let closing = format!("); it is kept as it stands and nothing is written; {stand}\n");
    assert!(err.starts_with(opening) && err.ends_with(&closing), "{err}");
    assert_eq!(snapshot([&files, &state]), before);
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// `reset` refuses with status 1 while an owner holds the state directory's lock and removes nothing. With the
/// lock free it empties the store's watermark and the volume's local record, keeps the key file, the host key,
/// the assignment and the mappings byte for byte, and seeds nothing: the store directory stands empty. The
/// assignment still verifies behind it, and a second `reset` removes nothing. The door's reset under another
/// directory's lock is refused and removes nothing of either directory. A `reset` that the store
/// directory refuses, for an entry that is no regular file, ends with status 1 and names the entry.
#[test]
fn reset_empties_the_volume_s_records_keeps_the_identities_and_refuses_under_a_held_lock() {
    let (files, state, config) = lab_host("reset", None);
    let config = config.to_str().expect("a path of text");
    let (status, ..) = invoked(&["init", "--config", config], Some(INSTANCE));
    assert_eq!(status, Some(DONE));
    let identities = [
        files.join("principals.1"),
        state.join("host.key"),
        state.join("assignment"),
        state.join("mappings"),
    ];
    let bytes = || {
        identities
            .clone()
            .map(|path| std::fs::read(path).expect("an identity"))
    };
    let kept = bytes();
    let lock = OwnerLock::acquire(&state).expect("the owner lock");
    lab_client(&lock, &mapping(DeviceKind::Ebs, 0x8061))
        .map(drop)
        .expect("the store's client");
    std::fs::write(state.join("authority"), b"a local record").expect("the local record");
    let before = snapshot([&files, &state]);
    let held = "kestrike-owner: reset: refused: the state directory's lock is held\n";
    assert_eq!(
        invoked(&["reset", "--config", config], Some(INSTANCE)),
        (Some(FAILED), String::new(), held.to_owned())
    );
    assert_eq!(snapshot([&files, &state]), before);
    drop(lock);
    let store = state.join(kestrike::soak::STORE_DIR);
    let stored = || {
        std::fs::read_dir(&store)
            .expect("the store directory")
            .count()
    };
    assert_eq!(stored(), 1, "the watermark");
    assert_eq!(
        invoked(&["reset", "--config", config], Some(INSTANCE)),
        (
            Some(DONE),
            "reset: 2 entries removed\n".to_owned(),
            String::new()
        )
    );
    assert_eq!(stored(), 0, "a reset seeds nothing");
    assert!(!state.join("authority").exists());
    assert_eq!(bytes(), kept);
    let lock = OwnerLock::acquire(&state).expect("the owner lock");
    lock.verified_assignment().expect("the assignment verifies");
    drop(lock);
    assert_eq!(
        invoked(&["reset", "--config", config], Some(INSTANCE)),
        (
            Some(DONE),
            "reset: 0 entries removed\n".to_owned(),
            String::new()
        )
    );
    // The door's reset under the lock of another directory than the one its places were admitted for
    // removes nothing of either host and makes no store directory.
    let (other_files, other_state, _) = lab_host("reset-other", None);
    std::fs::write(other_state.join("authority"), b"a local record").expect("the local record");
    let (provision, _) = kestrike::host::lab::lab_provision(Path::new(config), &Host::system())
        .expect("the configuration's places");
    let mut other = OwnerLock::acquire(&other_state).expect("the other host's lock");
    let before = snapshot([&state, &other_state]);
    let refused = provision
        .reset(&mut other)
        .expect_err("another directory's lock");
    assert!(
        refused.starts_with("the owner lock is of another directory"),
        "{refused}"
    );
    assert_eq!(snapshot([&state, &other_state]), before);
    drop(other);
    // A reset that ends short behind a configuration it accepted ends with status 1 and its reason.
    std::fs::create_dir(store.join("below")).expect("a directory in the store directory");
    let (status, out, err) = invoked(&["reset", "--config", config], Some(INSTANCE));
    assert_eq!((status, out.as_str()), (Some(FAILED), ""), "{err}");
    let opening = "kestrike-owner: reset: soak store: the entry \"below\" of the store directory";
    assert!(err.starts_with(opening), "{err}");
    for dir in [files, state, other_files, other_state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}
