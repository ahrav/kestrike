//! The lab cases: under the lab cfg each lab constructor returns its gate for the qualification of a verified
//! assignment, and each lab item of the kernel crate's lab door does what its documentation states.
//!
//! The cases verify one stored assignment, `assignment.hex` beside this file: the 658 bytes the kernel crate's
//! test build signs under [`KEY`] for its sample assignment with another owner than its instance. The signer
//! is that crate's own, so these cases reach none, and
//! the kernel crate's case `gates_closed_tests::the_lab_cases_assignment_is_the_one_the_test_build_signs` holds
//! the stored bytes to it, so a change of the assignment format fails that case with the bytes to store. The
//! cases of `init` and `reset` drive the lab module's two subcommands over a temporary host: a directory with a
//! configuration, and a state directory with mappings. The two cases behind them hold the pair that ends the
//! lab line to its form and to the two digests the kernel crate's `native` module states, and the last case
//! holds the word `format-set` to its dispatch and to the text the kernel crate writes for a digest; it reads
//! no digest through the word and starts no lab binary.

use std::ffi::OsString;
use std::fs::{DirBuilder, File};
use std::io::{self, ErrorKind, Read, Write};
use std::num::NonZeroU32;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant};

use kept_threads::child::{self, ExactChild};
use kestrike::bind::{
    DeviceKind, Eni, EniBinding, Host, Mappings, MappingsError, Metadata, NetState, NvmeBinding,
    OwnerLock, WcManifest, WcModule,
};
use kestrike::failover::acts::Act;
use kestrike::failover::admission::{AdmissionError, admit};
use kestrike::failover::assignment::{self, AssignmentError, AuthenticatedAssignment};
use kestrike::failover::attachments::{ControlPlane, InstanceId, Unlisted};
use kestrike::failover::bounds::Bounds;
use kestrike::failover::loss::{Cause, Phase, Receipt, Request};
use kestrike::failover::reconcile::{Noted, ReconcileError, StandbyGate, Touched, Written};
use kestrike::failover::records::{
    Ancestry, CreationSource, Host as OwnerHost, Layout, Lineage, Namespace, Reach, ShardRecord,
    VolumeId, VolumeRecord, VolumeState,
};
use kestrike::failover::report::ReportKey;
use kestrike::failover::report::zone_word::{Listed, Unheld, WORD_LEN, judge};
use kestrike::failover::single_reach::SingleReachCheck;
use kestrike::host::config::{Client, ClockSource, Config, RESERVATION_COMMANDS};
use kestrike::host::duties::Periods;
use kestrike::host::keys::PrincipalKeys;
use kestrike::host::lab::{LabListing, LabStop, lab_client, lab_clock};
use kestrike::host::{BuiltElsewhere, BuiltHere, HostGate, LabQualification};
use kestrike::net::ownership::{Shard, ShardGeneration};
use kestrike::storage::portable::{ClockScale, Trust};
use kestrike::storage::store::{Key, StoreError, Version};
use kestrike::storage::{OpenReason, ReservationLimits};

use super::lab::acts::{Asked, UNKNOWN, UNWRITTEN};
use super::lab::{DONE, FAILED, Lab, REFUSED, format_set, pair};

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

pub(crate) fn verified() -> AuthenticatedAssignment {
    assignment::verify(&signed(), &KEY).expect("the stored assignment verifies under its key")
}

/// What a simulated case states in the place of the host's answer: it opens no device.
pub(crate) fn simulated(_: &Host) -> Result<BuiltHere, BuiltElsewhere> {
    Ok(BuiltHere::no_device())
}

/// The stored assignment names another instance as its owner, so a qualification that took the owner's name
/// fails here.
#[test]
fn a_qualification_names_the_instance_and_the_volume_of_its_verified_assignment() {
    let qualification = LabQualification::new(&verified(), BuiltHere::no_device());
    assert_eq!(
        (qualification.instance(), qualification.volume()),
        ("i-0123456789abcdef0", "vol-0123456789abcdef0")
    );
}

#[test]
fn the_host_gate_s_lab_constructor_returns_a_gate_for_a_qualification() {
    let gate: HostGate = HostGate::lab(&LabQualification::new(&verified(), BuiltHere::no_device()));
    assert_eq!(size_of_val(&gate), 0);
}

#[test]
fn the_standby_gate_s_lab_constructor_returns_a_gate_for_a_qualification() {
    let gate: StandbyGate =
        StandbyGate::lab(&LabQualification::new(&verified(), BuiltHere::no_device()));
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
        engine_bytes: 1 << 28,
        engine_absent: false,
        clock: ClockSource::Fixture,
        store_call_us: 0,
        volume_iops: None,
        volume_bytes_per_sec: None,
        owners: 1,
        attachment: InstanceId::new(attachment).expect("an instance ID"),
    }
}

/// The configured listing names the configuration's own attachment for its own volume, the same at every
/// call, and lists nothing of another volume: one whose ID has the same length and differs in its last digit,
/// so a listing that compared lengths fails here. The listing is named through the lab door.
#[test]
fn the_configured_listing_names_the_configuration_s_attachment_for_its_own_volume_alone() {
    let volume = VolumeId::new("vol-0123456789abcdef0").expect("a volume ID");
    let mut listing: LabListing = configured("i-0123456789abcdef0").listing(volume);
    let listed = Ok(vec!["i-0123456789abcdef0".to_owned()]);
    assert_eq!(listing.attachments(&volume), listed);
    assert_eq!(listing.attachments(&volume), listed);
    let other = VolumeId::new("vol-0123456789abcdef1").expect("a volume ID");
    assert_eq!(listing.attachments(&other), Err(Unlisted));
    let mut foreign = configured("i-0123456789abcdef0").listing(other);
    assert_eq!(foreign.attachments(&volume), Err(Unlisted));
    assert_eq!(foreign.attachments(&other), listed);
    let mut second = configured("i-0fedcba9876543210").listing(volume);
    assert_eq!(
        second.attachments(&volume),
        Ok(vec!["i-0fedcba9876543210".to_owned()]),
        "the listing names the instance its configuration holds"
    );
}

/// The directory the cases' scratch root stands under: `home`, the environment's home, where it is absolute,
/// and this package's directory where it is missing, empty or relative.
fn scratch_base(home: Option<std::ffi::OsString>) -> PathBuf {
    home.map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")))
}

/// A fresh state directory for one row of a case: a 0700 directory of this user under the scratch root of the
/// user's home, which the state-directory rule admits where the temporary directory is open to others, or
/// under this package's directory where the environment names no absolute home. The directory is made with
/// one exclusive `mkdir` under a name with a random part, so it belongs to this call alone, whichever process
/// shares the root: a name another entry holds is passed over, and that entry stays as it is.
pub(crate) fn state_dir(row: &str) -> PathBuf {
    let base = scratch_base(std::env::var_os("HOME"));
    let root = base.join(".tmp/kestrike-owner-lab-tests");
    let owner = std::fs::metadata("/proc/self").expect("this process").uid();
    kestrike::bind::prepare_state_dir(&root, owner).expect("the scratch root");
    let mut urandom = File::open("/dev/urandom").expect("/dev/urandom opens");
    for _ in 0..8 {
        let mut random = [0; 8];
        urandom.read_exact(&mut random).expect("/dev/urandom reads");
        let random = u64::from_ne_bytes(random);
        let state = root.join(format!("{row}-{}-{random:016x}", std::process::id()));
        match DirBuilder::new().mode(0o700).create(&state) {
            Ok(()) => return state,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => panic!("create {}: {error}", state.display()),
        }
    }
    panic!("eight names under {} were all taken", root.display());
}

/// The mappings of a controller of `kind` at the PCI device `device` of Amazon's vendor ID. A record of the
/// EBS controller carries the serial its volume ID names, and one of local storage a stated serial.
pub(crate) fn mapping(kind: DeviceKind, device: u16) -> NvmeBinding {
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

/// Writes the mappings record of `state` as a bind leaves it: with `nvme` as its bound controller, or, where
/// `nvme` is `None`, with a network interface and no controller.
pub(crate) fn record(state: &Path, nvme: Option<&NvmeBinding>) {
    let interface = || EniBinding {
        eni: Eni {
            id: "eni-0123456789abcdef0".into(),
            mac: [0x0a, 0x11, 0x22, 0x33, 0x44, 0x55],
            ipv4: [10, 0, 1, 5].into(),
            subnet: "subnet-0123".into(),
            cidr: ([10, 0, 1, 0].into(), 24),
            device_number: 1,
            network_card: 0,
            netdev: "ens6".into(),
            bdf: "0000:00:06.0".into(),
        },
        original_driver: "ena".into(),
        original_override: None,
        net: NetState {
            mtu: NonZeroU32::new(9001).expect("an MTU"),
            up: true,
            addresses: vec!["10.0.1.5/24 brd 10.0.1.255".into()],
            routes: vec!["10.0.1.0/24 proto kernel scope link src 10.0.1.5".into()],
        },
        next_hops: Vec::new(),
    };
    let mappings = Mappings {
        instance: "i-0123456789abcdef0".into(),
        boot: "6f2a9a1c-0000-4000-8000-000000000001".into(),
        wc: WcManifest {
            kernel: "6.1.0-wc".into(),
            config_sha256: "aa".repeat(32),
            patch: "wc-1".into(),
            modules: Vec::new(),
        },
        nvme: nvme.cloned(),
        eni: nvme.is_none().then(interface),
        marks: kestrike::bind::Marks::default(),
    };
    let written = mappings.write(&state.join("mappings"));
    written.expect("the mappings record");
}

/// What a row's state directory records ahead of the lab client's open.
enum Recorded {
    /// No mappings record.
    Nothing,
    /// A record with this controller.
    Controller(NvmeBinding),
    Writable(NvmeBinding),
    /// A record with a network interface and no controller.
    Interface,
}

/// Whether `path` names a regular file with one link, read with no link followed: the fixture's own file,
/// which a case may read and write by its name. A link, a file with a second name, a FIFO and a directory are
/// none, and a case touches no such entry by its name.
fn own_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|entry| entry.file_type().is_file() && entry.nlink() == 1)
}

/// The most bytes [`read_own`] takes of a file: the lab store's watermark and the fixture's own files are a
/// few hundred bytes.
const OWN_BYTES: u64 = 1 << 16;

/// The bytes of `path` where it names the fixture's own file ([`own_file`]) at this look, and `None` for an
/// entry that is no such file at the look, which is not opened: each read of a file by its name takes the
/// look anew. The open that follows is by the name again, and it is a plain one: an entry that another
/// party exchanged for the file between the look and the open is opened, a FIFO there would be waited on,
/// and no case of this file has such a party. The file the open
/// returns is held to the look's file, by its device and inode, and to a regular file with one link,
/// and the read takes at most [`OWN_BYTES`] of it: a longer file reads as `None`.
fn read_own(path: &Path) -> Option<Vec<u8>> {
    let looked = std::fs::symlink_metadata(path).ok()?;
    if !(looked.file_type().is_file() && looked.nlink() == 1) {
        return None;
    }
    let file = File::open(path).ok()?;
    let opened = file.metadata().ok()?;
    let same = (opened.dev(), opened.ino()) == (looked.dev(), looked.ino());
    if !(same && opened.file_type().is_file() && opened.nlink() == 1) {
        return None;
    }
    let mut bytes = Vec::new();
    let read = file.take(OWN_BYTES + 1).read_to_end(&mut bytes).ok()?;
    (read as u64 <= OWN_BYTES).then_some(bytes)
}

/// What the lab client's case reads and does behind an open of the store ([`behind_an_open`]): the store's
/// names with the watermark's bytes, a second open, both reads again, the open over a damaged watermark, and
/// the watermark's bytes behind it.
type Behind = (
    (Result<Vec<String>, ErrorKind>, Option<Vec<u8>>),
    Result<(), String>,
    (Result<Vec<String>, ErrorKind>, Option<Vec<u8>>),
    Result<(), String>,
    Option<Vec<u8>>,
);

/// The answer of [`behind_an_open`] for a watermark it did not damage.
const UNDAMAGED: &str = "the watermark is not damaged behind this second open";

/// The answer of [`behind_an_open`] for a listing it did not make: the store's name no longer holds the
/// directory the steps began with.
const REPLACED: ErrorKind = ErrorKind::NotADirectory;

/// The device and inode of the directory `store` names, with no link followed at its last component, or
/// `None` where the name holds no directory, a link to one among them. A name that resolves through a link
/// above it gives the device and inode of the directory it then reaches.
fn held_dir(store: &Path) -> Option<(u64, u64)> {
    let entry = std::fs::symlink_metadata(store).ok()?;
    entry.is_dir().then(|| (entry.dev(), entry.ino()))
}

/// The steps of the lab client's case behind an open of the store, with `open` as a further open of it. They
/// run only where `admitted` holds, which the case sets where its row expects an admission, its open
/// returned a client and the store is a directory: beside any other open nothing is read, opened or
/// written, and the answer is `None`. The steps take the store's identity where they begin
/// ([`held_dir`]) and ask ahead of each step they make by a name, the listing, each read, the look and the
/// write, whether the store's name still holds that directory: behind a further open that left a link or
/// another directory there, or at a name above it, the listing answers [`REPLACED`] and nothing is read or
/// written. Each read of the watermark by its name stands behind a look, taken
/// anew, that finds the fixture's own file there ([`read_own`]), and the write that damages it behind such a
/// look ([`own_file`]) and behind a second open that returned a client: an open that left another entry
/// there is not read or truncated through. No case of this file has a party that replaces the store between
/// such a question and its step. [`fixture_rules`] holds each of the four gates.
fn behind_an_open(
    admitted: bool,
    store: &Path,
    watermark: &Path,
    mut open: impl FnMut() -> Result<(), String>,
) -> Option<Behind> {
    admitted.then(|| {
        let began = held_dir(store);
        let home = || began.is_some() && held_dir(store) == began;
        let listed = || if home() { stored(store) } else { Err(REPLACED) };
        let read = || home().then(|| read_own(watermark)).flatten();
        let seeded = (listed(), read());
        let second = open();
        let kept = (listed(), read());
        let own = home() && own_file(watermark);
        let damaged = match &second {
            Ok(()) if own && home() => std::fs::write(watermark, DAMAGED)
                .map_err(|error| error.to_string())
                .and_then(|()| open()),
            _ => Err(UNDAMAGED.to_owned()),
        };
        (seeded, second, kept, damaged, read())
    })
}

/// The fixture's own rules, which the cases rest on. The scratch base is the home where it is absolute and
/// the package's directory otherwise. Two calls of [`state_dir`] for one row give two directories, and the
/// second call and its directory's removal leave a file of the first as it was. [`own_file`] takes a regular
/// file with one link and refuses a link to it, the file once it has a second name, a directory and an
/// absent name, and [`read_own`] reads the file's bytes and opens neither a link to it nor the file once it
/// has a second name, nor a FIFO, which an open would wait on and whose name here is no UTF-8 text, and reads
/// no file past its bound. The steps
/// behind an open ([`behind_an_open`]) run nothing beside an open that is not the admitted one, and write
/// nothing behind a refused second open or over a link or a FIFO in the watermark's place; and behind a
/// further open that left a link to a sentinel directory at the store's name, or at the name of the directory
/// above it, they list, read and write nothing, and the sentinel directory's files stand as they stood.
fn fixture_rules() {
    let package = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for home in [None, Some(""), Some("relative/home")] {
        assert_eq!(scratch_base(home.map(Into::into)), package, "{home:?}");
    }
    let home = scratch_base(Some("/home/user".into()));
    assert_eq!(home, PathBuf::from("/home/user"));

    let first = state_dir("twice");
    let sentinel = first.join("sentinel");
    std::fs::write(&sentinel, b"kept").expect("the sentinel");
    let second = state_dir("twice");
    let beside = std::fs::read(&sentinel).ok();
    std::fs::remove_dir_all(&second).expect("the second directory's removal");
    let behind = std::fs::read(&sentinel).ok();
    let (link, twin) = (first.join("link"), first.join("twin"));
    std::os::unix::fs::symlink(&sentinel, &link).expect("a link");
    let own = [&sentinel, &link, &first, &twin].map(|path| own_file(path));
    let read = [&sentinel, &link].map(|path| read_own(path));
    // A FIFO under a name: the look refuses it and no open waits on it. Its name holds a byte that is no
    // UTF-8 text, which the sender's argument carries as it is. A file past the bound reads as none.
    let fifo = first.join(std::ffi::OsStr::from_bytes(b"fifo-\xff"));
    let long = first.join("long");
    let made = sent(
        "mkfifo",
        &[fifo.as_os_str()],
        Instant::now() + Duration::from_secs(30),
    );
    std::fs::write(&long, vec![0; OWN_BYTES as usize + 1]).expect("a long file");
    let apart = (
        made.map(|status| status.success()),
        own_file(&fifo),
        read_own(&fifo),
        read_own(&long).map(|bytes| bytes.len()),
    );
    // The steps behind an open, over a link to the sentinel, the FIFO and a file of the fixture's own in the
    // watermark's place, with a counted stand-in for the further open.
    let plain = first.join("plain");
    std::fs::write(&plain, b"kept").expect("a file of the fixture's own");
    let opens = std::cell::Cell::new(0);
    let open = |answer: Result<(), String>| {
        let opens = &opens;
        move || {
            opens.set(opens.get() + 1);
            answer.clone()
        }
    };
    let standing = || [&sentinel, &plain].map(|path| std::fs::read(path).ok());
    let kept = Some(b"kept".to_vec());
    let undamaged = || Err::<(), _>(UNDAMAGED.to_owned());
    // Beside an open that is not the admitted one: nothing is read, opened or written.
    let idle =
        [&link, &fifo, &plain].map(|at| behind_an_open(false, &first, at, open(Ok(()))).is_none());
    assert_eq!(
        (idle, opens.get(), standing()),
        ([true; 3], 0, [kept.clone(), kept.clone()]),
        "beside an open that is not the admitted one"
    );
    // Behind an admitted open whose second open is refused: the fixture's own file is not written.
    let closed = behind_an_open(true, &first, &plain, open(Err("refused".to_owned())));
    assert_eq!(
        (closed.map(|steps| steps.3), standing()),
        (Some(undamaged()), [kept.clone(), kept.clone()]),
        "behind a refused second open"
    );
    // Behind an admitted open that left a link in the watermark's place: the link's target is as it stood.
    let linked = behind_an_open(true, &first, &link, open(Ok(())));
    assert_eq!(
        (linked.map(|steps| (steps.3, steps.4)), standing()),
        (Some((undamaged(), None)), [kept.clone(), kept.clone()]),
        "over a link in the watermark's place"
    );
    // And one that left a FIFO there: no step opens it, so none waits on it.
    let piped = behind_an_open(true, &first, &fifo, open(Ok(())));
    assert_eq!(
        piped.map(|steps| (steps.3, steps.4)),
        Some((undamaged(), None)),
        "over a FIFO in the watermark's place"
    );
    // A further open that leaves a link to a sentinel directory at the store's name, with either answer, or
    // at the name of the directory above the store: the steps ahead of it read the store, and the steps
    // behind it list, read and write nothing, so the sentinel directory's files stand as they stood.
    let swaps = [
        (Ok(()), "above/held", "aside/held"),
        (Err("refused".to_owned()), "above/held", "aside/held"),
        (Ok(()), "above", "aside"),
    ];
    for (round, (answer, name, target)) in swaps.into_iter().enumerate() {
        let root = first.join(format!("round-{round}"));
        let (store, aside) = (root.join("above/held"), root.join("aside/held"));
        for (dir, bytes) in [(&store, &b"own"[..]), (&aside, &b"kept"[..])] {
            std::fs::create_dir_all(dir).expect("a directory of the fixture's own");
            std::fs::write(dir.join("watermark"), bytes).expect("its watermark");
        }
        std::fs::write(aside.join("sentinel"), b"kept").expect("the sentinel");
        let (name, target) = (root.join(name), root.join(target));
        let swap = || {
            if !std::fs::symlink_metadata(&name).is_ok_and(|entry| entry.is_symlink()) {
                std::fs::rename(&name, root.join("moved")).expect("the directory moves aside");
                std::os::unix::fs::symlink(&target, &name).expect("a link at its name");
            }
            answer.clone()
        };
        let steps = behind_an_open(true, &store, &store.join("watermark"), swap);
        let stands = ["watermark", "sentinel"].map(|file| std::fs::read(aside.join(file)).ok());
        assert_eq!(
            (
                steps.map(|steps| (steps.0.1, steps.2, steps.3, steps.4)),
                stands
            ),
            (
                Some((
                    Some(b"own".to_vec()),
                    (Err(REPLACED), None),
                    undamaged(),
                    None
                )),
                [kept.clone(), kept.clone()]
            ),
            "behind an open that left a link to a sentinel directory, round {round}"
        );
    }
    std::fs::hard_link(&sentinel, &twin).expect("a second name");
    let shared = [&sentinel, &twin].map(|path| own_file(path));
    let unread = [&sentinel, &twin].map(|path| read_own(path));
    std::fs::remove_dir_all(&first).expect("the first directory's removal");
    assert_ne!(first, second, "two calls for one row");
    assert_eq!((beside, behind), (kept.clone(), kept.clone()));
    assert_eq!(
        own,
        [true, false, false, false],
        "the file, a link to it, a directory, an absent name"
    );
    assert_eq!(shared, [false, false], "a file with two names");
    assert_eq!(read, [kept, None], "the file's bytes, and a link unopened");
    assert_eq!(unread, [None, None], "a file with two names is not opened");
    assert_eq!(
        apart,
        (Ok(true), false, None, None),
        "(a FIFO is made, it is no file of the fixture's, it is not opened, a file past the bound)"
    );
}

/// The lab client test uses this string as the expected refusal for a single-reach mapping.
fn single(kind: &str, reach: Reach) -> String {
    let code = OpenReason::SingleReach(SingleReachCheck::Unsupplied);
    format!(
        "the mappings record kind {kind} on reach {reach:?}, which this build's device acceptance does not serve: {code}"
    )
}

/// The driver's refusal of a mapping whose kind and controller state no ownership mechanism.
fn unattached(kind: &str) -> String {
    format!("the mappings record kind {kind}, which the driver does not attach")
}

/// The names in the directory `store`, in order, or the kind of the error that kept them unread.
fn stored(store: &Path) -> Result<Vec<String>, ErrorKind> {
    let entries = std::fs::read_dir(store).map_err(|error| error.kind())?;
    let named = entries.map(|entry| {
        let name = entry.map_err(|error| error.kind())?.file_name();
        name.into_string().map_err(|_| ErrorKind::InvalidData)
    });
    let mut names = named.collect::<Result<Vec<String>, ErrorKind>>()?;
    names.sort_unstable();
    Ok(names)
}

/// The text the store gives for a watermark whose bytes are [`DAMAGED`].
const UNREAD: &str = "soak watermark: invalid data; restore the soak store that last attached this volume, or bind a replacement volume into a new state directory";

/// Bytes no watermark log decodes from.
const DAMAGED: &[u8] = b"damaged";

/// Behind the admitted open, whose view reads the directory's record while a lane thread of a scope the lock
/// outlives owns the client, the store holds
/// the watermark and no record; a second open leaves the store's names and the watermark's bytes as they
/// stood; and an open over a damaged watermark is refused and leaves its bytes. The case reads and damages
/// the watermark by its name only where the open ahead of each step returned a client, the store is a
/// directory, the store's name still holds that directory ahead of each step, by its device and inode, and a
/// look taken anew at each step finds the fixture's own regular file with one link there
/// ([`behind_an_open`], [`own_file`], [`read_own`]); [`fixture_rules`] holds the
/// fixture's helpers to their own rules first.
#[test]
fn the_lab_client_serves_a_shared_mapping_and_refuses_every_other_ahead_of_the_store_directory() {
    fixture_rules();
    let _locks = locking();
    let ebs = || mapping(DeviceKind::Ebs, 0x8061);
    let local = || mapping(DeviceKind::Nvme, 0xcd01);
    let pair = |row, kind, device, refusal| {
        let nvme = mapping(kind, device);
        (row, Recorded::Controller(nvme.clone()), nvme, refusal)
    };
    let broken =
        |row, nvme: NvmeBinding, refusal: String| (row, Recorded::Nothing, nvme, Some(refusal));
    let another = || {
        Some(
            "soak store: the mappings of the locked state directory record another binding"
                .to_owned(),
        )
    };
    let serial = NvmeBinding {
        serial: "vol0123456789abcdef1".into(),
        ..ebs()
    };
    let moved = NvmeBinding {
        bdf: "0000:00:1e.0".into(),
        ..ebs()
    };
    let absent = std::io::Error::from_raw_os_error(2);
    let rows = [
        pair("shared", DeviceKind::Ebs, 0x8061, None),
        pair("instance", DeviceKind::Nvme, 0xcd01, Some(single("nvme", Reach::Instance))),
        pair("attached", DeviceKind::Hdd, 0x8061, Some(single("hdd", Reach::Attached))),
        pair("disk", DeviceKind::Hdd, 0xcd02, Some(single("hdd", Reach::Instance))),
        pair("ebs-local", DeviceKind::Ebs, 0xcd01, Some(unattached("ebs"))),
        pair("ebs-disk", DeviceKind::Ebs, 0xcd02, Some(unattached("ebs"))),
        pair("nvme-volume", DeviceKind::Nvme, 0x8061, Some(unattached("nvme"))),
        pair("nvme-disk", DeviceKind::Nvme, 0xcd02, Some(unattached("nvme"))),
        pair("hdd-local", DeviceKind::Hdd, 0xcd01, Some(unattached("hdd"))),
        broken(
            "serial",
            serial,
            "the mappings record kind ebs with serial \"vol0123456789abcdef1\", whose identity row the driver refuses for volume vol-0123456789abcdef0".to_owned(),
        ),
        broken(
            "namespace",
            NvmeBinding { nsid: 0, ..ebs() },
            "the mappings record namespace ID 0x0, which names no single namespace".to_owned(),
        ),
        broken(
            "geometry",
            NvmeBinding { sector_size: 0, ..ebs() },
            "the mappings record sector size 0 and capacity 1073741824, which no attach accepts".to_owned(),
        ),
        broken(
            "both",
            NvmeBinding { nsid: 0, ..local() },
            single("nvme", Reach::Instance),
        ),
        broken(
            "unrecorded",
            ebs(),
            format!("mappings: {:?}", MappingsError::Io(absent)),
        ),
        ("moved", Recorded::Controller(moved), ebs(), another()),
        ("writable", Recorded::Writable(ebs()), ebs(), None),
        // The directory records a controller of local storage at the shared mapping's own address, and then
        // a network interface with no controller: a comparison of the address alone, or one that passes
        // over a record with no controller, admits these.
        ("single", Recorded::Controller(local()), ebs(), another()),
        ("interface", Recorded::Interface, ebs(), another()),
    ];
    for (row, recorded, nvme, refusal) in rows {
        let state = state_dir(row);
        let mut lock = OwnerLock::acquire(&state).expect("the state directory's owner lock");
        match &recorded {
            Recorded::Nothing => {}
            Recorded::Controller(recorded) | Recorded::Writable(recorded) => {
                record(&state, Some(recorded));
            }
            Recorded::Interface => record(&state, None),
        }
        let refusal = match &recorded {
            Recorded::Writable(_) => {
                let entry = state.join("mappings");
                let bits = std::fs::Permissions::from_mode(0o666);
                std::fs::set_permissions(&entry, bits).expect("the record's mode");
                let owner = std::fs::metadata(&entry).expect("the record").uid();
                Some(format!(
                    "mappings: Io(Custom {{ kind: InvalidData, error: Unruled {{ path: \"{}\", owner: \
                     {owner}, mode: 0666 }} }})",
                    entry.display()
                ))
            }
            _ => refusal,
        };
        let store = state.join(kestrike::soak::STORE_DIR);
        let watermark = store.join("watermark");
        // The view the call returns reads the directory's record while the client lives: a lane thread of a
        // scope the lock outlives owns the client until the caller's read is done, which the closed channel
        // tells it.
        let first = lab_client(&mut lock, &nvme, 0).map(|(view, client, _)| {
            std::thread::scope(|lanes| {
                let (done, read_done) = std::sync::mpsc::channel::<()>();
                let lane = lanes.spawn(move || {
                    let _ = read_done.recv();
                    drop(client);
                });
                let read = view.mappings().ok().and_then(|mappings| mappings.nvme);
                drop(done);
                lane.join().expect("the lane's thread");
                read
            })
        });
        let made = std::fs::symlink_metadata(&store)
            .map(|entry| entry.is_dir())
            .map_err(|error| error.kind());
        // Behind an admitted open: what it left, a second open, and an open over a damaged watermark. The
        // steps run only where the open the row expects is the open it got, and each step by a name only
        // while the store's name holds the directory the steps began with. Each read of the watermark by
        // its name stands behind a look, taken anew, that finds the fixture's own file there ([`read_own`]),
        // and the write that damages it behind such a look and behind a second open that returned a client:
        // an open that left another entry there is not read or truncated through, and the row fails below.
        let admitted = refusal.is_none() && first.is_ok() && made == Ok(true);
        let reopened = behind_an_open(admitted, &store, &watermark, || {
            lab_client(&mut lock, &nvme, 0).map(drop)
        });
        drop(lock);
        std::fs::remove_dir_all(&state).expect("the state directory's removal");
        let Some(text) = refusal else {
            assert_eq!((first, made), (Ok(Some(nvme)), Ok(true)), "{row}");
            let (seeded, second, kept, damaged, left) = reopened.expect("an admitted row");
            let names = Ok(vec!["watermark".to_owned()]);
            assert_eq!(seeded.0, names, "{row}: a store with no record");
            assert!(
                seeded.1.is_some(),
                "{row}: the watermark is the store's own file and reads"
            );
            assert_eq!(second, Ok(()), "{row}: a second open of the store");
            assert_eq!(
                kept, seeded,
                "{row}: the second open leaves the store as it stood"
            );
            assert_eq!(
                damaged,
                Err(UNREAD.to_owned()),
                "{row}: a damaged watermark"
            );
            assert_eq!(
                left.as_deref(),
                Some(DAMAGED),
                "{row}: the refused open's bytes"
            );
            continue;
        };
        assert_eq!(first, Err(text), "{row}");
        assert_eq!(
            made,
            Err(ErrorKind::NotFound),
            "{row}: the refusal stands ahead of the store directory"
        );
    }
}

/// Whether this process catches SIGTERM: bit 14 of the `SigCgt` line of its status.
fn catches_sigterm() -> bool {
    let status = std::fs::read_to_string("/proc/self/status").expect("this process's status");
    let caught = status.lines().find_map(|line| line.strip_prefix("SigCgt:"));
    let caught = u64::from_str_radix(caught.expect("a SigCgt line").trim(), 16).expect("a mask");
    caught & (1 << 14) != 0
}

/// The libtest ID of the lab stop's case, which its child runs alone.
const STOP_CASE: &str =
    "lab_tests::the_lab_stop_s_flag_reads_set_behind_a_sigterm_and_one_guard_holds_the_signal";

/// The report the lab stop's child writes once its first guard stands, reads unset and has refused a second
/// install: the parent sends the signal behind it and not before.
const ARMED: &str = "armed";

/// The owner locks of this process's cases against the child processes it starts. A child holds a copy of
/// every descriptor of the process from its fork to its exec, an owner lock's among them, and the lock
/// stands until the last copy closes: a case that releases a lock in that window and takes it again, itself
/// or through a command it runs in this process, is refused. A case that takes an owner lock holds this for
/// reading from its start to its end ([`locking`]), and each start of a child holds it for writing across
/// the start alone ([`spawning`]), which returns behind the child's exec: no child is forked while a case
/// holds an owner lock's descriptor. A case that does both starts its children first.
static CHILDREN: RwLock<()> = RwLock::new(());

/// Held by a case from ahead of its first owner lock to its end.
pub(crate) fn locking() -> RwLockReadGuard<'static, ()> {
    CHILDREN.read().unwrap_or_else(PoisonError::into_inner)
}

/// Held across the start of a child process alone.
pub(crate) fn spawning() -> RwLockWriteGuard<'static, ()> {
    CHILDREN.write().unwrap_or_else(PoisonError::into_inner)
}

/// Runs `program` with `args` as this process's own child, its three streams at the null device, polls it
/// until `deadline`, and kills and reaps it there: the sender is waited for on every path, so none outlives
/// the call, and nothing it prints reaches a stream of this process or of a supervised child. An argument is
/// an OS string, so a path that is no UTF-8 text reaches the program byte for byte. Returns its
/// exit status, or the words of what kept it from one.
/// The child is started while no case holds an owner lock ([`spawning`]).
fn sent<A: AsRef<std::ffi::OsStr>>(
    program: &str,
    args: &[A],
    deadline: Instant,
) -> Result<ExitStatus, String> {
    let started = {
        let _alone = spawning();
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    };
    let mut sender = started.map_err(|error| format!("{program} did not start: {error}"))?;
    loop {
        match sender.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            polled => {
                let killed = sender.kill();
                let reaped = sender.wait().map(|status| status.to_string());
                return Err(format!(
                    "{program} ran past its deadline or its poll failed ({polled:?}): killed {killed:?}, reaped {reaped:?}"
                ));
            }
        }
    }
}

/// The lab stop's guard in a process of its own, the child of the case below: the flag reads unset behind
/// the install, a second install is refused while the first lives and leaves the flag unset, and the child
/// reports [`ARMED`]. Once a SIGTERM reached the process the flag reads set; a second install is refused
/// again, with the request the live guard holds left set, and admitted behind the first one's drop, where it
/// clears the flag.
fn guarded_stop() {
    crate::run::tests::one_case_child();
    let busy = || {
        let second = LabStop::install()
            .err()
            .expect("one guard holds the signal");
        (second.kind(), second.raw_os_error())
    };
    let stop = LabStop::install().expect("the first guard");
    assert!(!stop.flag().load(Ordering::Acquire));
    assert!(catches_sigterm(), "the install set no handler for SIGTERM");
    assert_eq!(busy(), (ErrorKind::Other, None));
    assert!(
        !stop.flag().load(Ordering::Acquire),
        "the refused install left the live guard's request unset"
    );
    child::report(ARMED);
    let bound = Instant::now() + Duration::from_secs(30);
    while !stop.flag().load(Ordering::Acquire) {
        assert!(
            Instant::now() < bound,
            "no SIGTERM set the flag in thirty seconds"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(busy(), (ErrorKind::Other, None));
    assert!(
        stop.flag().load(Ordering::Acquire),
        "the refused install left the live guard's request set"
    );
    drop(stop);
    let next = LabStop::install().expect("a guard behind the first one's drop");
    assert!(
        !next.flag().load(Ordering::Acquire),
        "the install clears the flag"
    );
}

/// The lab stop's flag reads unset behind the install and set once a SIGTERM reached the process, and one
/// guard holds the signal: a second install is refused while the first lives, ahead of the signal with the
/// flag left unset and behind it with the request left set, and admitted behind its drop, where it clears
/// the flag ([`guarded_stop`]). The guard lives in a child process of the case alone, so the test runner
/// keeps its own action for SIGTERM. The case sends the signal only behind the child's report that its guard
/// stands, and through the process descriptor its supervisor holds for that child
/// ([`ExactChild::terminate`]): the descriptor names that child whatever its process ID names by then, and a
/// supervisor whose first wait reaped the child sends nothing, so the case fails on that refusal and signals
/// no other process. The case holds [`sent`], through which the fixture's rules start a program, to both of
/// its rules first: a sender finds its three streams at the null
/// device, and one that runs past its deadline is killed and reaped there.
#[test]
fn the_lab_stop_s_flag_reads_set_behind_a_sigterm_and_one_guard_holds_the_signal() {
    let caller = std::thread::current();
    assert_eq!(caller.name(), Some(STOP_CASE), "the case names its own ID");
    if child::is_child(STOP_CASE) {
        child::report(&child::entered(STOP_CASE));
        guarded_stop();
        return;
    }
    let null =
        "for fd in 0 1 2; do [ \"$(readlink /proc/$$/fd/$fd)\" = /dev/null ] || exit 9; done";
    let quiet = sent(
        "sh",
        &["-c", null],
        Instant::now() + Duration::from_secs(30),
    );
    assert_eq!(
        quiet.map(|status| status.code()),
        Ok(Some(0)),
        "the sender's three streams are the null device"
    );
    let started = Instant::now();
    let stalled = sent("sleep", &["20"], started + Duration::from_millis(200));
    let ran = started.elapsed();
    assert!(
        stalled.as_ref().is_err_and(
            |ended| ended.ends_with("killed Ok(()), reaped Ok(\"signal: 9 (SIGKILL)\")")
        ),
        "a sender past its deadline is killed and reaped: {stalled:?}"
    );
    assert!(
        ran < Duration::from_secs(10),
        "the sender's deadline bounds it: {ran:?}"
    );

    let deadline = Instant::now() + Duration::from_secs(60);
    let started = {
        let _alone = spawning();
        ExactChild::spawn(STOP_CASE, &[])
    };
    let mut guarded = started.unwrap_or_else(|error| panic!("spawn {STOP_CASE}: {error}"));
    let armed = std::iter::from_fn(|| guarded.next_report(deadline)).any(|report| report == ARMED);
    let delivered = armed.then(|| guarded.terminate().map_err(|error| error.to_string()));
    let outcome = guarded.finish(deadline);
    assert!(armed, "the child's guard never stood: {outcome:?}");
    assert_eq!(
        delivered,
        Some(Ok(())),
        "the signal goes to the child through its process descriptor"
    );
    assert!(
        child::credited(STOP_CASE, &outcome),
        "{STOP_CASE} in a fresh child: {outcome:?}"
    );
}

/// The instance the lab host of the `init` and `reset` cases reads as its own, which its mappings name.
pub(crate) const INSTANCE: &str = "i-0123456789abcdef0";

/// A lab host's two directories for one case: one that holds the configuration `owner.conf` and, by its
/// `keys` line, the key file `principals.1`, and a state directory that holds the mappings of an EBS volume
/// bound on [`INSTANCE`]. `keys` replaces the key file's path where a row names another.
pub(crate) fn lab_host(
    row: &str,
    keys: Option<&dyn Fn(&Path) -> PathBuf>,
) -> (PathBuf, PathBuf, PathBuf) {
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
        marks: kestrike::bind::Marks::default(),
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
         volume_bytes=1073741824\nkeys_max=1024\nobject_bytes=253888\nattachment={INSTANCE}\n",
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
pub(crate) fn snapshot(dirs: [&Path; 2]) -> Vec<(PathBuf, u32, Vec<u8>)> {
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
pub(crate) const BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000001";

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
pub(crate) fn invoked(words: &[&str], instance: Option<&str>) -> (Option<u8>, String, String) {
    invoked_in(words, instance.map(|instance| (instance, BOOT)))
}

/// As [`invoked`], on a host whose instance and boot read as `identity`.
fn invoked_in(words: &[&str], identity: Option<(&str, &str)>) -> (Option<u8>, String, String) {
    invoked_on(words, identity, &Reader(Some(ZONE)))
}

/// A host for the `init` and `reset` cases: the running host's root and devices, with a `sys` and a `proc`
/// tree of its own under a new directory, which the second value names for its removal. The trees hold the
/// two files a host's identity is read from, with `identity` as their text where it gives one, and a copy of
/// the running thread's mount table, which the admission of the configuration's places reads. The trees are
/// directories of the mount they stand on and no `sysfs` or `proc` mount: the plain reader
/// (`Host::instance_and_boot`) reads the two files, and the reader the binder stamps by takes neither for
/// the kernel's text, so an invocation on this host is given its read of the identity ([`invoked_with`]).
pub(crate) fn identity_host(identity: Option<(&str, &str)>) -> (Host, PathBuf) {
    let trees = std::fs::canonicalize(state_dir("host")).expect("the trees' directory");
    let (sys, proc) = (trees.join("sys"), trees.join("proc"));
    let texts = [
        (
            sys.join("devices/virtual/dmi/id/board_asset_tag"),
            identity.map(|(instance, _)| instance),
        ),
        (
            proc.join("sys/kernel/random/boot_id"),
            identity.map(|(_, boot)| boot),
        ),
    ];
    for (path, text) in texts {
        let above = path.parent().expect("the file's directory");
        std::fs::create_dir_all(above).expect("the tree");
        if let Some(text) = text {
            // The kernel ends each text with a line feed.
            std::fs::write(&path, format!("{text}\n")).expect("an identity file");
        }
    }
    let table = std::fs::read("/proc/thread-self/mountinfo").expect("the mount table");
    std::fs::create_dir_all(proc.join("thread-self")).expect("the tree");
    std::fs::write(proc.join("thread-self/mountinfo"), table).expect("the mount table");
    let host = Host {
        root: "/".into(),
        sys,
        proc,
        dev: "/dev".into(),
    };
    (host, trees)
}

/// As [`invoked_in`], on a host whose metadata reads as `metadata`.
fn invoked_on(
    words: &[&str],
    identity: Option<(&str, &str)>,
    metadata: &dyn Metadata,
) -> (Option<u8>, String, String) {
    let (host, trees) = identity_host(identity);
    let ended = invoked_with(words, &host, identity, metadata);
    std::fs::remove_dir_all(trees).expect("the trees' removal");
    ended
}

/// The status and the text of the two streams of one invocation with `words` on `host`, whose read of its
/// instance and boot gives `identity` and whose metadata reads as `metadata`.
fn invoked_with(
    words: &[&str],
    host: &Host,
    identity: Option<(&str, &str)>,
    metadata: &dyn Metadata,
) -> (Option<u8>, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut lab = Lab {
        host,
        built: &simulated,
        identity: &|| identity.map(|(instance, boot)| (instance.to_owned(), boot.to_owned())),
        metadata,
        out: &mut out,
        err: &mut err,
    };
    let words: Vec<OsString> = words.iter().map(OsString::from).collect();
    let status = lab.invoked(&words);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("text");
    (status, text(out), text(err))
}

/// A lab build loads the key `store_call_us` up to the file's own deadline of a store call, here 5,000 us, and a
/// file without the key asks no pace. A value above that deadline is refused by the key's name, since no call of a
/// table lasts longer, and so is a text that is no number.
#[test]
fn a_lab_build_loads_the_key_store_call_us_up_to_the_file_s_store_deadline() {
    let (files, state, config) = lab_host("store-paced", None);
    let text = std::fs::read_to_string(&config).expect("the configuration's text");
    let loaded = |line: &str| {
        let path = config.with_file_name("paced.conf");
        crate::run::tests::private(&path, &format!("{text}{line}"));
        let loaded = Config::load(&path).map(|config| config.store_call_us);
        std::fs::remove_file(path).expect("the file's removal");
        loaded.map_err(|refused| format!("{refused:?}"))
    };
    assert_eq!(loaded(""), Ok(0));
    assert_eq!(loaded("store_call_us=0\n"), Ok(0));
    assert_eq!(loaded("store_call_us=5000\n"), Ok(5_000));
    for value in ["5001", "", "x"] {
        let refused = loaded(&format!("store_call_us={value}\n")).expect_err(value);
        assert!(
            refused.contains("Value") && refused.contains("store_call_us"),
            "{refused}"
        );
    }
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// `init` in a temporary state directory writes the principal key file, the host key and the assignment, each
/// closed to group and others. The key source loads the key file for the configuration's clients, and the
/// owner lock verifies the assignment, whose qualification names this host's instance and the volume of its
/// mappings, and which names the zone the host's metadata reports. A second `init` keeps all three and
/// changes no byte of either directory.
#[test]
fn init_writes_files_the_loaders_accept_and_a_second_init_changes_no_byte() {
    let _locks = locking();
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
    let qualification = LabQualification::new(&verified, BuiltHere::no_device());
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

/// `init` over the root of a drive that two owners share writes the host key and an assignment in each `owner.<k>`,
/// and its one line names each owner, its range and its directory. A staging file that it sweeps out of an owner's
/// directory is named there. A second `init` keeps every file, and a `reset` keeps them too and removes each owner's
/// local records.
#[test]
fn init_over_a_root_of_two_owners_names_each_owner_s_files_in_its_one_line() {
    let _locks = locking();
    let (files, state, config) = lab_host("init-owners", None);
    let drive = NvmeBinding {
        volume: "vol-0123456789abcd".into(),
        ..mapping(DeviceKind::Nvme, 0xcd01)
    };
    record(&state, Some(&drive));
    let owners = [0, 1].map(|owner| state.join(format!("owner.{owner}")));
    for owner in &owners {
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(owner)
            .expect("an owner's directory");
        record(owner, None);
    }
    let left = owners[1].join("host.key.tmp");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&left)
        .expect("a staging file");
    file.write_all(&[7; 32]).expect("a whole host key");
    let text = std::fs::read_to_string(&config).expect("the configuration");
    std::fs::write(&config, text + "owners=2\n").expect("the count of owners");
    let words = ["init", "--config", config.to_str().expect("a path of text")];
    let line = |word: &str| {
        let [first, second] = [0, 1].map(|owner: usize| {
            let dir = owners[owner].display();
            format!(
                "owner {owner} of vol-0123456789abcd2{owner} in {dir}: the host key {word}, the assignment {word}"
            )
        });
        format!(
            "init: the principal key file {word}, the host key {word}, the assignment {word}; {first}; {second}; \
             no shipped build starts several owners\n"
        )
    };
    let (status, out, err) = invoked(&words, Some(INSTANCE));
    assert_eq!((status, out), (Some(DONE), line("written")), "{err}");
    let user = std::fs::metadata(&state)
        .expect("the state directory")
        .uid();
    assert_eq!(
        err,
        format!(
            "kestrike-owner: init: removed the staging entry \"host.key.tmp\" in {}: a file of user {user} with \
             one name, 32 bytes that its record's proof accepts\n",
            owners[1].display()
        )
    );
    let before = [
        snapshot([&files, &state]),
        snapshot([&owners[0], &owners[1]]),
    ];
    let second = invoked(&words, Some(INSTANCE));
    assert_eq!(second, (Some(DONE), line("kept"), String::new()));
    let behind = [
        snapshot([&files, &state]),
        snapshot([&owners[0], &owners[1]]),
    ];
    assert_eq!(behind, before);
    for owner in &owners {
        std::fs::write(owner.join("authority"), b"a local record").expect("a local record");
    }
    let config = config.to_str().expect("a path of text");
    let reset = invoked(&["reset", "--config", config], Some(INSTANCE));
    let removed = "reset: 2 entries removed\n".to_owned();
    assert_eq!(reset, (Some(DONE), removed, String::new()));
    assert_eq!(snapshot([&owners[0], &owners[1]]), before[1]);
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// `init` signs the assignment for the zone the host's metadata reports and publishes nothing where that zone
/// cannot be read. A reader that fails, and one whose body is no zone's name, each end `init` with status 1
/// ahead of the owner lock with no byte of either directory changed. A reader that names another zone than
/// the other cases' gives an assignment of that zone, which admission takes for a shared volume on that zone
/// and refuses on another. An assignment that stands for another zone than the
/// reader names is refused, since a start's admission refuses it, and is kept as it stands.
#[test]
fn init_signs_for_the_zone_the_metadata_reports_and_publishes_nothing_where_it_cannot_be_read() {
    let _locks = locking();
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
    // Admission over the files `init` wrote under the zone its seam gave: a shared volume is admitted on
    // that zone and refused on another.
    let shared = ("vol-0123456789abcdef0", Reach::Shared);
    let zone = |az: &'static str| move || Ok(az.to_owned());
    assert!(admit(&verified, INSTANCE, zone("lab-1b"), shared).is_ok());
    let elsewhere = admit(&verified, INSTANCE, zone(ZONE), shared);
    assert_eq!(elsewhere.err(), Some(AdmissionError::Az));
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

/// `init` under a link at a staging name and `reset` under a link at a local record's name each end with
/// status 1 and remove nothing: a record write removes the entry under its file's staging name, and a reset
/// removes the local records, and neither removes an entry that is no regular file. The link an operator
/// placed, the file it names and every other entry of both directories stand as they were.
#[test]
fn init_and_reset_refuse_a_link_under_a_name_they_remove_and_leave_it_as_it_was() {
    let _locks = locking();
    let (files, state, config) = lab_host("removed", None);
    let config = config.to_str().expect("a path of text");
    let target = files.join("kept");
    std::fs::write(&target, b"an operator's file").expect("the operator's file");
    let placed = |link: &Path| std::os::unix::fs::symlink(&target, link).expect("a link");
    let stands = |link: &Path| {
        assert_eq!(std::fs::read_link(link).expect("the link"), target);
        assert_eq!(
            std::fs::read(&target).expect("the file"),
            b"an operator's file"
        );
    };
    let staged = state.join("host.key.tmp");
    placed(&staged);
    // The lock's file stands from here on, as behind any command that took the lock.
    drop(OwnerLock::acquire(&state).expect("the owner lock"));
    let before = snapshot([&files, &state]);
    let (status, out, err) = invoked(&["init", "--config", config], Some(INSTANCE));
    assert_eq!((status, out.as_str()), (Some(FAILED), ""), "{err}");
    let refused = "init: the staging name of the host key links an entry that is no regular file";
    assert!(
        err.contains(refused) && err.ends_with("none of the three files stands\n"),
        "{err}"
    );
    assert_eq!(snapshot([&files, &state]), before, "nothing is written");
    stands(&staged);
    std::fs::remove_file(&staged).expect("the link's removal");
    let (status, ..) = invoked(&["init", "--config", config], Some(INSTANCE));
    assert_eq!(status, Some(DONE));
    // A first reset makes the store directory, as every open of the store does.
    let (status, ..) = invoked(&["reset", "--config", config], Some(INSTANCE));
    assert_eq!(status, Some(DONE));
    std::fs::write(state.join("authority"), b"a local record").expect("the local record");
    let record = state.join("authority-refused-0a1b");
    placed(&record);
    let before = snapshot([&files, &state]);
    let (status, out, err) = invoked(&["reset", "--config", config], Some(INSTANCE));
    assert_eq!((status, out.as_str()), (Some(FAILED), ""), "{err}");
    let refused = "the entry \"authority-refused-0a1b\" of the state directory is no regular file";
    assert!(err.contains(refused), "{err}");
    assert_eq!(snapshot([&files, &state]), before, "nothing is removed");
    stands(&record);
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// A bad configuration exits 2 before the owner lock is taken, for `init` and for `reset`: a configuration
/// file that is absent, and one whose key file is named as a record's staging name, as an entry of the state
/// directory, the supervisor's record and the open file among them, as a file of the store directory, which a
/// reset empties, by a path that continues past its
/// file's name, by one whose directory is a regular file, which the record writer refuses, by one whose
/// last component is a link, which no start follows, or by a name whose staging name its directory cannot
/// hold. A command line of one of the two
/// words in another form than the usage's exits 2
/// with the usage. Each leaves both directories as they stood, with no lock file. An invocation whose first
/// word is none of the lab module's five, `init`, `reset`, `retire`, `abandon` and `zone-word`, `run` among them,
/// prints nothing here and is left to the binary's entry, which
/// answers `run`, `supervise`, `status`, `launch` and `page` through their own modules, `format-set` through the lab
/// module's `format_set` and the exercise's four words through the module `exercise`, and refuses every other.
#[test]
fn a_bad_configuration_or_command_line_exits_2_ahead_of_the_owner_lock() {
    let _locks = locking();
    let staged: &dyn Fn(&Path) -> PathBuf = &|state| state.join("host.key.tmp");
    let entry: &dyn Fn(&Path) -> PathBuf = &|state| state.join("assignment");
    // A key file under the name of one of the supervisor's two record files, which the owner's list of its
    // state directory's names reserves.
    let record: &dyn Fn(&Path) -> PathBuf = &|state| state.join("supervisor");
    let opened: &dyn Fn(&Path) -> PathBuf = &|state| state.join("open");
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
    // A key path that continues past its file's name, which the record writer refuses: neither command runs
    // under it, so a reset empties nothing for a configuration `init` ends on.
    let past: &dyn Fn(&Path) -> PathBuf =
        &|state| PathBuf::from(format!("{}/principals.1/", state.display()));
    let dot: &dyn Fn(&Path) -> PathBuf =
        &|state| PathBuf::from(format!("{}/principals.1/.", state.display()));
    // A key path whose directory is a regular file: the record writer opens no directory there.
    let under: &dyn Fn(&Path) -> PathBuf = &|state| {
        let plain = state.join("plain");
        std::fs::write(&plain, b"a file").expect("a regular file");
        plain.join("principals.1")
    };
    // A key path whose last component is a link to a file under a directory another user can write: the
    // admission judged the link's own directory, and the loader follows no final link.
    let ended: &dyn Fn(&Path) -> PathBuf = &|state| {
        let open = state.join("exposed");
        std::fs::create_dir(&open).expect("a directory");
        let wide = <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o777);
        std::fs::set_permissions(&open, wide).expect("the directory's mode");
        let exposed = open.join("keys");
        std::fs::write(&exposed, b"a file another user can replace").expect("a file");
        let link = state.join("principals.1");
        std::os::unix::fs::symlink(&exposed, &link).expect("a link");
        link
    };
    // A key file's name of 252 bytes, which the directory holds and whose staging name, four bytes longer,
    // it does not: `init` could stage no file under it, and `reset` empties nothing for such a configuration.
    let named: &dyn Fn(&Path) -> PathBuf = &|state| state.join("k".repeat(252));
    let rows = [
        ("staged", Some(staged), "ends in \".tmp\" or \".displaced\""),
        (
            "entry",
            Some(entry),
            "an entry of the owner's state directory",
        ),
        (
            "record",
            Some(record),
            "an entry of the owner's state directory",
        ),
        (
            "opened",
            Some(opened),
            "an entry of the owner's state directory",
        ),
        ("stored", Some(stored), "at or below the store directory"),
        ("linked", Some(linked), "runs through"),
        ("past", Some(past), "continues past its file's name"),
        ("dot", Some(dot), "continues past its file's name"),
        // The refusal names the file in the directory's place, where the admission ends, and not the path
        // below it.
        ("under", Some(under), "/plain\n"),
        ("ended", Some(ended), "ends in a link at"),
        (
            "named",
            Some(named),
            "the staging name of the principal key file",
        ),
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
            "kestrike-owner: usage: kestrike-owner init --config FILE\n       kestrike-owner init --config FILE none\n       kestrike-owner reset --config FILE\n"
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
        "--takeover",
        "unsettled",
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

/// `init` on a host whose instance or boot cannot be read fails with status 1 ahead of the owner lock and
/// writes nothing: the host's identity is one read of both, and the line names both.
#[test]
fn init_on_a_host_whose_instance_cannot_be_read_fails_ahead_of_the_owner_lock() {
    let _locks = locking();
    let (files, state, config) = lab_host("unread", None);
    let before = snapshot([&files, &state]);
    let words = ["init", "--config", config.to_str().expect("a path of text")];
    let unread = "kestrike-owner: init: the host's instance or its boot cannot be read\n";
    assert_eq!(
        invoked(&words, None),
        (Some(FAILED), String::new(), unread.to_owned())
    );
    assert_eq!(snapshot([&files, &state]), before);
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// `init` takes the host's instance and boot from the read its invocation gives and reads neither file
/// itself. On a host whose two files hold the mappings' own text, which the plain reader reads, an invocation
/// whose read gives none, as the reader the binder stamps by does where a mount covers either file, fails
/// with status 1 ahead of the owner lock, with the line of an identity that cannot be read, and publishes
/// nothing: a start reads past no cover either, so an assignment signed for the covered text is one it would
/// not find its host in. Over the same directories an invocation whose read gives the pair writes the three
/// files. The process's own invocation gives the reader the binder stamps by and no other: the module's
/// text calls `shown_instance_and_boot` once, in that invocation, and names the plain reader nowhere. That a
/// mount over either file makes that reader give none is shown by the kernel crate's cases of
/// `shown_instance_and_boot` under a cover and by no case of this binary, which cannot make the mounts that
/// reader admits.
#[test]
fn init_on_a_host_whose_instance_or_boot_a_mount_covers_fails_ahead_of_the_owner_lock() {
    let _locks = locking();
    let (files, state, config) = lab_host("covered", None);
    let before = snapshot([&files, &state]);
    let words = ["init", "--config", config.to_str().expect("a path of text")];
    let unread = "kestrike-owner: init: the host's instance or its boot cannot be read\n";
    let identity = (INSTANCE, BOOT);
    let (host, trees) = identity_host(Some(identity));
    // The two files' text is the mappings' own: a reader that reads past a cover takes it.
    let named = (INSTANCE.to_owned(), BOOT.to_owned());
    assert_eq!(host.instance_and_boot(), Some(named));
    assert_eq!(
        invoked_with(&words, &host, None, &Reader(Some(ZONE))),
        (Some(FAILED), String::new(), unread.to_owned())
    );
    assert_eq!(snapshot([&files, &state]), before, "nothing is published");
    let wrote =
        "init: the principal key file written, the host key written, the assignment written\n";
    assert_eq!(
        invoked_with(&words, &host, Some(identity), &Reader(Some(ZONE))),
        (Some(DONE), wrote.to_owned(), String::new()),
        "the read gives the pair"
    );
    // The read the process's own invocation gives, by the module's text.
    let module = include_str!("lab.rs");
    let invocation = module
        .split_once("pub(crate) fn invoked(words: &[OsString]) -> Option<u8> {")
        .and_then(|(_, behind)| behind.split_once("\n}\n"))
        .map(|(body, _)| body)
        .expect("the process's own invocation");
    let given = "identity: &|| host.shown_instance_and_boot(),";
    assert!(invocation.contains(given), "{invocation}");
    let count = |reader: &str| module.matches(reader).count();
    assert_eq!(count("shown_instance_and_boot("), 1, "one call");
    assert_eq!(
        count("instance_and_boot"),
        count("shown_instance_and_boot"),
        "the plain reader is named nowhere"
    );
    for dir in [files, state, trees] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// `init` on a host whose instance is another than the one its mappings were written on fails with status 1
/// under the lock, with a line that says why and that none of the three files stands. `init` while an owner
/// holds the state directory's lock fails with status 1 and writes nothing, the key file outside the locked
/// directory among what it leaves unwritten.
#[test]
fn init_under_another_instance_or_a_held_lock_fails_with_status_1_and_writes_nothing() {
    let _locks = locking();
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
    let _locks = locking();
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
    let _locks = locking();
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
    let mut lock = OwnerLock::acquire(&state).expect("the owner lock");
    lab_client(&mut lock, &mapping(DeviceKind::Ebs, 0x8061), 0)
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
    let (refused, _) = provision.reset(&mut other);
    let refused = refused.expect_err("another directory's lock");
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

const SERVED: &str = "vol-0123456789abcdef0";
const MADE: &str = "vol-0a";
const STRAY: &str = "vol-0b";
const OTHERS: &str = "vol-0c";

fn volume(name: &str) -> VolumeId {
    VolumeId::new(name).expect("a volume ID")
}

fn shard(number: u32) -> Shard {
    Shard::new(number).expect("a shard")
}

fn seed_records(state: &Path) {
    let mut lock = OwnerLock::acquire(state).expect("the owner lock");
    let opened = lab_client(&mut lock, &mapping(DeviceKind::Ebs, 0x8061), 0);
    let (_, mut client, (own, host, namespace)) = opened.expect("the store's client");
    let generation = |number| ShardGeneration::new(number).expect("a generation");
    let layout = Layout {
        units: 1 << 18,
        slots: 2,
        slot_units: 8,
        entries: 64,
    };
    let record = |name: &str, state: VolumeState, named: u32| VolumeRecord {
        volume: volume(name),
        state,
        source: CreationSource::Provisioned,
        lineage: Lineage::None,
        modification: None,
        layout,
        next: 0,
        forced: false,
        fence: 0,
        pairs: Vec::new(),
        events: Vec::new(),
        shard: Some(shard(named)),
    };
    for held in [
        record(SERVED, VolumeState::Active, 1),
        record(MADE, VolumeState::Provisioning, 1),
        record(STRAY, VolumeState::Active, 1),
        record(OTHERS, VolumeState::Active, 2),
    ] {
        let key = Key::Volume(held.volume);
        client.create(key, held).expect("a volume record");
    }
    let owned = shard_record((own, generation(3)), host, namespace);
    client.create_shard(owned).expect("the shard record");
    let receipt = Receipt {
        request: Request {
            namespace,
            shard: own,
            generation: generation(4),
        },
        layout,
        attempt: 1,
        phase: Phase::Created(volume(MADE)),
        held: false,
        released: false,
        fence: None,
        judged: None,
        cause: Cause::Loss,
    };
    let key = Key::Replacement(own);
    client.create(key, receipt).expect("the receipt");
}

fn shard_record(
    (shard, generation): (Shard, ShardGeneration),
    owner: OwnerHost,
    namespace: Namespace,
) -> ShardRecord {
    ShardRecord {
        shard,
        generation,
        active: volume(SERVED),
        owner,
        attempts: 0,
        spare: None,
        checkpoint: None,
        cut: 0,
        pages: std::num::NonZeroU16::MIN,
        page_cap: NonZeroU32::new(4096).expect("a page cap"),
        namespace,
        ancestry: Ancestry::default(),
        standby: None,
        reach: Reach::Shared,
        label: None,
        binding: None,
    }
}

#[test]
fn an_act_word_refuses_every_other_command_line_and_a_configuration_with_status_2() {
    let _locks = locking();
    let (files, state, config) = lab_host("act-words", None);
    let config = config.to_str().expect("a path of text");
    let before = snapshot([&files, &state]);
    let usage = "kestrike-owner: usage: kestrike-owner retire --config FILE --shard ID --volume ID\n       kestrike-owner abandon --config FILE --shard ID --volume ID --others N\n";
    let lines: [&[&str]; 23] = [
        &["retire"],
        &["abandon"],
        &["retire", "--config", config],
        &["retire", "--config", config, "--shard", "1"],
        &["retire", "--config", config, "--shard", "1", "--volume"],
        &[
            "retire", "--state", config, "--shard", "1", "--volume", MADE,
        ],
        &[
            "retire", "--config", config, "--volume", "1", "--volume", MADE,
        ],
        &[
            "retire", "--shard", "1", "--config", config, "--volume", MADE,
        ],
        &[
            "retire", "--config", config, "--shard", "1", "--others", "0",
        ],
        &[
            "retire", "--config", config, "--shard", "0", "--volume", MADE,
        ],
        &[
            "retire", "--config", config, "--shard", "01", "--volume", MADE,
        ],
        &[
            "retire", "--config", config, "--shard", "+1", "--volume", MADE,
        ],
        &[
            "retire",
            "--config",
            config,
            "--shard",
            "4294967296",
            "--volume",
            MADE,
        ],
        &[
            "retire", "--config", config, "--shard", "1", "--volume", "0a",
        ],
        &[
            "retire", "--config", config, "--shard", "1", "--volume", MADE, "again",
        ],
        &["abandon", "--config", config, "--shard", "1"],
        &[
            "abandon", "--config", config, "--shard", "1", "--volume", MADE,
        ],
        &[
            "abandon", "--config", config, "--shard", "1", "--others", "0",
        ],
        &[
            "abandon", "--config", config, "--shard", "1", "--others", "0", "--volume", MADE,
        ],
        &[
            "abandon", "--config", config, "--shard", "1", "--volume", "0a", "--others", "0",
        ],
        &[
            "abandon", "--config", config, "--shard", "1", "--volume", MADE, "--others", "-1",
        ],
        &[
            "abandon", "--config", config, "--shard", "1", "--volume", MADE, "--others", "+1",
        ],
        &[
            "abandon", "--config", config, "--shard", "1", "--volume", MADE, "--others", "one",
        ],
    ];
    for line in lines {
        let refused = (Some(REFUSED), String::new(), usage.to_owned());
        assert_eq!(invoked(line, Some(INSTANCE)), refused, "{line:?}");
    }
    let absent = files.join("absent.conf");
    let absent = absent.to_str().expect("a path of text");
    for (word, count) in [("retire", &[][..]), ("abandon", &["--others", "0"])] {
        let line = [word, "--config", absent, "--shard", "1", "--volume", MADE];
        let (status, out, err) = invoked(&[&line, count].concat(), Some(INSTANCE));
        let opening = format!("kestrike-owner: {word}: the configuration is refused: ");
        assert_eq!((status, out.as_str()), (Some(REFUSED), ""), "{err}");
        assert!(err.starts_with(&opening), "{err}");
    }
    assert_eq!(snapshot([&files, &state]), before);
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

#[test]
fn the_act_words_run_over_the_state_directory_s_store_and_report_its_versions() {
    let _locks = locking();
    let (files, state, config) = lab_host("acts", None);
    let config = config.to_str().expect("a path of text");
    let retire = |shard, volume| {
        let line = [
            "retire", "--config", config, "--shard", shard, "--volume", volume,
        ];
        invoked(&line, Some(INSTANCE))
    };
    let abandon = |volume, others| {
        let line = [
            "abandon", "--config", config, "--shard", "1", "--volume", volume, "--others", others,
        ];
        invoked(&line, Some(INSTANCE))
    };
    let failed = |line: &str| {
        let line = format!("kestrike-owner: {line}\n");
        (Some(FAILED), String::new(), line)
    };
    let done = |line: &str| (Some(DONE), format!("{line}\n"), String::new());
    let store = state.join(kestrike::soak::STORE_DIR);
    for (status, _, err) in [retire("1", STRAY), abandon(MADE, "0")] {
        assert_eq!(status, Some(FAILED));
        assert!(err.contains(": the assignment: "), "{err}");
        assert!(!store.exists(), "an unverified assignment opens no store");
    }
    let (status, ..) = invoked(&["init", "--config", config], Some(INSTANCE));
    assert_eq!(status, Some(DONE));
    seed_records(&state);
    let held = OwnerLock::acquire(&state).expect("the owner lock");
    let before = snapshot([&store, &state]);
    let locked = "refused: the state directory's lock is held";
    assert_eq!(retire("1", STRAY), failed(&format!("retire: {locked}")));
    assert_eq!(abandon(MADE, "0"), failed(&format!("abandon: {locked}")));
    assert_eq!(snapshot([&store, &state]), before);
    drop(held);
    let unwritten = "volume record read at 1, not written; shard record read at 1, not written";
    let rows = [
        ("1", SERVED, format!("refused Named: {unwritten}")),
        ("1", OTHERS, format!("refused ForeignVolume: {unwritten}")),
        (
            "2",
            STRAY,
            "failed Store(Absent): volume record read at 1, not written; shard record not read"
                .to_owned(),
        ),
    ];
    for (shard, volume, end) in rows {
        assert_eq!(retire(shard, volume), failed(&format!("retire: {end}")));
    }
    let retired = "volume record read at 1, written at 2; shard record read at 1, written at 2";
    assert_eq!(
        retire("1", STRAY),
        done(&format!("retire: committed: {retired}"))
    );
    let again = "volume record read at 2, already retired; shard record read at 2, written at 3";
    assert_eq!(
        retire("1", STRAY),
        done(&format!("retire: committed: {again}"))
    );
    let unread = "volume record not read; shard record not read";
    let other = format!("{unread}; receipt read at 1, not written; attempt 1 recorded {MADE}");
    assert_eq!(
        abandon(STRAY, "1"),
        failed(&format!("abandon: refused Stale: {other}"))
    );
    let moved = "volume record read at 1, written at 2; shard record read at 3, written at 4; receipt read at 1, written at 2";
    let opened = format!("attempt 1 recorded {MADE}; attempt 2 opened held");
    assert_eq!(
        abandon(MADE, "1"),
        done(&format!("abandon: committed: {moved}; {opened}"))
    );
    let held = format!("{unread}; receipt read at 2, not written; attempt 2 recorded no volume");
    assert_eq!(
        abandon(MADE, "0"),
        failed(&format!("abandon: refused Held: {held}"))
    );
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// The word `zone-word` takes its one command line and writes no word where its evidence fails: for an
/// assignment that does not verify under the host key beside it, an absent one and one whose key file holds
/// another key; for a host whose instance or boot cannot be read; for mappings of another boot than the host
/// shows; for an assignment that names another instance than the host shows, over mappings that are that
/// host's own, as a state directory carried to another machine reads there; for mappings of this host and boot
/// that bind another volume than the assignment names, or none; for a binary that the host's own
/// answer says another host built; and at a path where an entry
/// stands, a file, which keeps its bytes, or a link that names nothing, which is followed to no new file. A
/// command that skips the host's answer, takes an unverified assignment, one of another instance or one of
/// a volume the host's mappings do not bind, or opens its file over one that stands writes a word in one of
/// these rows.
#[test]
fn the_word_zone_word_writes_no_word_without_its_evidence_and_none_over_a_file_that_stands() {
    let _locks = locking();
    let (files, state, config) = lab_host("zone-word-refused", None);
    let config = config.to_str().expect("a path of text");
    let out = files.join("word");
    let path = out.to_str().expect("a path of text");
    let line = [
        "zone-word",
        "--config",
        config,
        "--host",
        "12",
        "--out",
        path,
    ];
    let usage = "kestrike-owner: usage: kestrike-owner zone-word --config FILE --host N --out PATH [none]\n       a lab build's word for the service of its zone: N is this host's number in the zone's directory, and PATH takes the word as one new file; the last word none asks for the word of a host that binds no volume, which states none\n";
    let others: [&[&str]; 7] = [
        &["zone-word"],
        &["zone-word", "--config", config, "--host", "12"],
        &[
            "zone-word",
            "--config",
            config,
            "--host",
            "0",
            "--out",
            path,
        ],
        &[
            "zone-word",
            "--config",
            config,
            "--host",
            "012",
            "--out",
            path,
        ],
        &[
            "zone-word",
            "--config",
            config,
            "--host",
            "twelve",
            "--out",
            path,
        ],
        &[
            "zone-word",
            "--host",
            "12",
            "--config",
            config,
            "--out",
            path,
        ],
        &[
            "zone-word",
            "--config",
            config,
            "--host",
            "12",
            "--out",
            path,
            "again",
        ],
    ];
    for other in others {
        let refused = (Some(REFUSED), String::new(), usage.to_owned());
        assert_eq!(invoked(other, Some(INSTANCE)), refused, "{other:?}");
    }
    let unverified = |cause: &str| {
        let (status, written, err) = invoked(&line, Some(INSTANCE));
        assert_eq!((status, written.as_str()), (Some(FAILED), ""), "{err}");
        let short = format!("kestrike-owner: zone-word: the assignment: {cause}\n");
        assert_eq!(err, short);
        assert!(!out.exists(), "an unverified assignment gives no word");
    };
    unverified("HostKey");
    let (status, ..) = invoked(&["init", "--config", config], Some(INSTANCE));
    assert_eq!(status, Some(DONE));
    let key_file = state.join("host.key");
    let key = std::fs::read(&key_file).expect("the host key");
    std::fs::write(&key_file, [0x43; 32]).expect("another key in the host key's file");
    unverified("Assignment(Tag)");
    std::fs::write(&key_file, &key).expect("the host key again");

    let short = |identity: Option<(&str, &str)>, reason: &str| {
        let (status, written, err) = invoked_in(&line, identity);
        assert_eq!((status, written.as_str()), (Some(FAILED), ""), "{err}");
        assert_eq!(err, format!("kestrike-owner: zone-word: {reason}\n"));
        assert!(!out.exists(), "{reason}");
    };
    short(None, "the host's instance or its boot cannot be read");
    let later = "6f2a9a1c-0000-4000-8000-000000000002";
    let unheld = "the mappings are not this host's from this boot: Boot";
    short(Some((INSTANCE, later)), unheld);
    // The mappings become another machine's own, and the assignment still names the machine `init` ran on.
    let other = "i-0fedcba9876543210";
    let mapped = kestrike::bind::mappings_path(&state);
    let own = {
        let lock = OwnerLock::acquire(&state).expect("the owner lock");
        lock.mappings().expect("the mappings")
    };
    let put = |mappings: &Mappings| {
        std::fs::remove_file(&mapped).expect("the mappings' removal");
        mappings.write(&mapped).expect("the mappings");
    };
    put(&Mappings {
        instance: other.into(),
        ..own.clone()
    });
    short(Some((other, BOOT)), "the assignment: Instance");
    // The mappings are this host's from this boot and bind another volume than the assignment names, or none.
    let mut elsewhere = own.clone();
    elsewhere.nvme.as_mut().expect("a controller").volume = STRAY.into();
    put(&elsewhere);
    short(Some((INSTANCE, BOOT)), "the assignment: Volume");
    std::fs::remove_file(&mapped).expect("the mappings' removal");
    record(&state, None);
    short(Some((INSTANCE, BOOT)), "the mappings record no volume");
    put(&own);

    // This test build names no instance that this host shows, so the host's own answer refuses it.
    let (host, trees) = identity_host(Some((INSTANCE, BOOT)));
    let (mut written, mut err) = (Vec::new(), Vec::new());
    let mut lab = Lab {
        host: &host,
        built: &BuiltHere::ask,
        identity: &|| Some((INSTANCE.to_owned(), BOOT.to_owned())),
        metadata: &Reader(Some(ZONE)),
        out: &mut written,
        err: &mut err,
    };
    let words: Vec<OsString> = line.iter().map(OsString::from).collect();
    let status = lab.invoked(&words);
    std::fs::remove_dir_all(trees).expect("the trees' removal");
    let err = String::from_utf8(err).expect("text");
    assert_eq!((status, written.len()), (Some(FAILED), 0), "{err}");
    assert!(
        err.starts_with("kestrike-owner: zone-word: this lab build names ")
            && err.ends_with(": build it on the host that runs it\n"),
        "{err}"
    );
    assert!(!out.exists(), "another host's binary gives no word");

    std::fs::write(&out, b"kept").expect("a file at the word's path");
    let stands = format!(
        "kestrike-owner: zone-word: refused: {path} stands, and a word goes to a new file alone\n"
    );
    let refused = (Some(FAILED), String::new(), stands);
    assert_eq!(invoked(&line, Some(INSTANCE)), refused);
    assert_eq!(std::fs::read(&out).expect("the file"), b"kept");
    std::fs::remove_file(&out).expect("the file's removal");
    let nowhere = files.join("nowhere");
    std::os::unix::fs::symlink(&nowhere, &out).expect("a link that names nothing");
    assert_eq!(invoked(&line, Some(INSTANCE)), refused);
    assert!(!nowhere.exists(), "the link is followed to no new file");
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// Behind `init` the word `zone-word` writes one new file and changes nothing in the state directory, and the
/// file holds a word that the zone's judgment takes under the report key of this host's key, which is the key
/// a directory holds for the host: for the host's number, its instance and its zone, it names the volume of
/// the host's mappings. Under another key, under another number and in another zone the same bytes hold for
/// nobody, so a command that sealed under another key than the report key of its host key, or wrote another
/// number or zone than its evidence gives, fails here.
#[test]
fn the_word_zone_word_writes_one_new_file_whose_word_holds_under_the_report_key_of_its_host_key() {
    let _locks = locking();
    let (files, state, config) = lab_host("zone-word", None);
    let config = config.to_str().expect("a path of text");
    let (status, ..) = invoked(&["init", "--config", config], Some(INSTANCE));
    assert_eq!(status, Some(DONE));
    let out = files.join("word");
    let path = out.to_str().expect("a path of text");
    let before = snapshot([&state, &state]);
    let line = [
        "zone-word",
        "--config",
        config,
        "--host",
        "12",
        "--out",
        path,
    ];
    let done = format!("zone-word: the word of host 12 is written to {path}\n");
    assert_eq!(
        invoked(&line, Some(INSTANCE)),
        (Some(DONE), done, String::new())
    );
    assert_eq!(snapshot([&state, &state]), before);
    let word = std::fs::read(&out).expect("the word's file");
    assert_eq!(word.len(), WORD_LEN);

    let key = std::fs::read(state.join("host.key")).expect("the host key");
    let key: [u8; 32] = key.try_into().expect("a key of 32 bytes");
    let host = |number| OwnerHost::new(number).expect("a host's number");
    let listed = |number, key: &[u8; 32]| Listed {
        host: host(number),
        instance: InstanceId::new(INSTANCE).expect("an instance's name"),
        key: ReportKey::derive(key),
    };
    let zone = judge(&[&word], &[listed(12, &key)], ZONE);
    assert_eq!(zone.hosts(), [(host(12), Ok(()))]);
    assert!(zone.names(&volume(SERVED)));
    let rows = [
        (listed(12, &KEY), ZONE, Unheld::Seal),
        (listed(13, &key), ZONE, Unheld::None),
        (listed(12, &key), "lab-1b", Unheld::Zone),
    ];
    for (listed, named, unheld) in rows {
        let zone = judge(&[&word], &[listed], named);
        assert_eq!(zone.hosts(), [(listed.host, Err(unheld))]);
        assert!(!zone.names(&volume(SERVED)));
    }
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// The word `none` behind the command line asks for the word of a host that binds no volume, and the command
/// writes it where the state directory's record is absent and where it is this host's from this boot and binds
/// none: the same word both times, with the volume's field zero throughout, which the zone's judgment takes
/// for the host's number, instance and zone under the report key of its host key and which names no volume.
/// The host's assignment names the volume the host is to get; the word does not state it and the line says so.
/// Beside the full word of another host for that same volume, as a lab's run stands ahead of the attach, the
/// zone's answer is yes and the full word alone names the volume. `init` signs for the volume that the record
/// binds, so the record stands for `init` and goes behind it: the command reads the
/// record and no device, so a host that holds its volume and whose record a person removed gets this word
/// too, and nobody then names its volume. A command that stated the assignment's volume under `none`, or
/// that changed the state directory, fails here.
#[test]
fn the_word_zone_word_with_none_writes_the_word_of_no_volume_where_the_record_is_absent_or_binds_none()
 {
    let _locks = locking();
    let (files, state, config) = lab_host("zone-word-none", None);
    let config = config.to_str().expect("a path of text");
    let (status, ..) = invoked(&["init", "--config", config], Some(INSTANCE));
    assert_eq!(status, Some(DONE));
    let host = |number| OwnerHost::new(number).expect("a host's number");
    let listed = |number, instance: &str, key: &[u8; 32]| Listed {
        host: host(number),
        instance: InstanceId::new(instance).expect("an instance's name"),
        key: ReportKey::derive(key),
    };
    let key_of = |state: &Path| -> [u8; 32] {
        let key = std::fs::read(state.join("host.key")).expect("the host key");
        key.try_into().expect("a key of 32 bytes")
    };
    let key = key_of(&state);
    let mapped = kestrike::bind::mappings_path(&state);
    std::fs::remove_file(&mapped).expect("the mappings' removal");
    let mut words = Vec::new();
    for binds_none in [false, true] {
        if binds_none {
            record(&state, None);
        }
        let out = files.join(format!("word-{binds_none}"));
        let path = out.to_str().expect("a path of text");
        let before = snapshot([&state, &state]);
        let line = [
            "zone-word",
            "--config",
            config,
            "--host",
            "12",
            "--out",
            path,
            "none",
        ];
        let done = format!(
            "zone-word: the word of host 12 is written to {path}: it states that this host binds no \
             volume, and not the volume that its assignment names\n"
        );
        assert_eq!(
            invoked(&line, Some(INSTANCE)),
            (Some(DONE), done, String::new())
        );
        assert_eq!(snapshot([&state, &state]), before);
        let word = std::fs::read(&out).expect("the word's file");
        assert_eq!(word.len(), WORD_LEN);
        assert_eq!(word[78..142], [0; 64], "the volume's field");
        let zone = judge(&[&word], &[listed(12, INSTANCE, &key)], ZONE);
        assert_eq!(zone.hosts(), [(host(12), Ok(()))]);
        assert!(zone.holds() && !zone.names(&volume(SERVED)));
        words.push(word);
    }
    assert_eq!(words[0], words[1], "one word for both records");

    // The host that binds the volume, under another instance and a key of its own, gives its full word.
    let other = "i-0fedcba9876543210";
    let (held_files, held_state, held_config) = lab_host("zone-word-none-beside", None);
    let held_config = held_config.to_str().expect("a path of text");
    let held_mapped = kestrike::bind::mappings_path(&held_state);
    let own = {
        let lock = OwnerLock::acquire(&held_state).expect("the owner lock");
        lock.mappings().expect("the mappings")
    };
    std::fs::remove_file(&held_mapped).expect("the mappings' removal");
    let elsewhere = Mappings {
        instance: other.into(),
        ..own
    };
    elsewhere.write(&held_mapped).expect("the mappings");
    let (status, ..) = invoked(&["init", "--config", held_config], Some(other));
    assert_eq!(status, Some(DONE));
    let held_out = held_files.join("word");
    let line = [
        "zone-word",
        "--config",
        held_config,
        "--host",
        "11",
        "--out",
        held_out.to_str().expect("a path of text"),
    ];
    let (status, ..) = invoked(&line, Some(other));
    assert_eq!(status, Some(DONE));
    let full = std::fs::read(&held_out).expect("the word's file");
    let listing = [
        listed(11, other, &key_of(&held_state)),
        listed(12, INSTANCE, &key),
    ];
    let zone = judge(&[&full, &words[0]], &listing, ZONE);
    assert_eq!(zone.hosts(), [(host(11), Ok(())), (host(12), Ok(()))]);
    assert!(zone.names(&volume(SERVED)));
    let zone = judge(&[&words[0]], &listing[1..], ZONE);
    assert!(zone.holds() && !zone.names(&volume(SERVED)));
    for dir in [files, state, held_files, held_state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// The word of no volume is written only where the call says `none` and the host shows that it binds none.
/// Another last word than `none` is another command line. With `none`, a record of this host and boot that
/// binds a volume is turned down with the call that host may use in its place, ahead of `init` and behind
/// it, so a host that binds a volume hands in no
/// word of no volume by this command; so are a record of another boot or another instance that binds none, a
/// record whose text does not read and a link at the record's name, none of which is an absent record; and
/// over an absent record, an assignment that names another instance than the host shows, one that does not
/// verify under the key beside it, and a host whose instance or boot cannot be read; and an owner's
/// directory below a drive's record, which binds no volume of its own while its host holds the drive.
/// Without `none` the
/// record that binds no volume and the absent record are turned down as a call of six words always was. A
/// command that took the record's silence for the word `none`, took each failed read for an absent record,
/// or skipped the record under `none` writes a word in one of these rows. The last row is open and shows the
/// limit of the one before it: with the record above an owner's directory removed by a person, the command
/// sees no drive and writes the word, as it does for a host whose own record a person removed.
#[test]
fn the_word_zone_word_writes_no_word_of_no_volume_without_the_word_none_or_against_the_host_s_record()
 {
    let _locks = locking();
    let (files, state, config) = lab_host("zone-word-none-refused", None);
    let config = config.to_str().expect("a path of text");
    let out = files.join("word");
    let path = out.to_str().expect("a path of text");
    let plain = [
        "zone-word",
        "--config",
        config,
        "--host",
        "12",
        "--out",
        path,
    ];
    let with = |last: &[&'static str]| [&plain[..], last].concat();
    let none = with(&["none"]);
    let usage = "kestrike-owner: usage: kestrike-owner zone-word --config FILE --host N --out PATH [none]\n       a lab build's word for the service of its zone: N is this host's number in the zone's directory, and PATH takes the word as one new file; the last word none asks for the word of a host that binds no volume, which states none\n";
    for last in [&["None"][..], &["--none"], &[""], &["none", "none"]] {
        let refused = (Some(REFUSED), String::new(), usage.to_owned());
        assert_eq!(invoked(&with(last), Some(INSTANCE)), refused, "{last:?}");
    }
    let short = |line: &[&str], identity: Option<(&str, &str)>, reason: &str| {
        let (status, written, err) = invoked_in(line, identity);
        assert_eq!((status, written.as_str()), (Some(FAILED), ""), "{err}");
        let told = format!("kestrike-owner: zone-word: {reason}");
        assert!(err.starts_with(&told) && err.ends_with('\n'), "{err}");
        assert!(!out.exists(), "{reason}");
    };
    let own = Some((INSTANCE, BOOT));
    let bound = "the mappings bind a volume, and the word none is for a host that binds none: this host \
                 gives its word by the call without none\n";
    short(&none, own, bound);
    let (status, ..) = invoked(&["init", "--config", config], Some(INSTANCE));
    assert_eq!(status, Some(DONE));
    short(&none, own, bound);

    // A record that binds no volume: this host's from this boot without the word, and not this host's with it.
    let mapped = kestrike::bind::mappings_path(&state);
    std::fs::remove_file(&mapped).expect("the mappings' removal");
    record(&state, None);
    short(&plain, own, "the mappings record no volume\n");
    let later = "6f2a9a1c-0000-4000-8000-000000000002";
    let unheld = "the mappings are not this host's from this boot";
    short(&none, Some((INSTANCE, later)), &format!("{unheld}: Boot\n"));
    let other = "i-0fedcba9876543210";
    short(&none, Some((other, BOOT)), &format!("{unheld}: Instance\n"));

    // A record that does not read is no absent record.
    std::fs::write(&mapped, b"no record\n").expect("a text that is no record");
    short(&none, own, "the mappings: Version\n");
    std::fs::remove_file(&mapped).expect("the mappings' removal");
    std::os::unix::fs::symlink(files.join("nowhere"), &mapped)
        .expect("a link at the record's name");
    short(&none, own, "the mappings: Io(");
    std::fs::remove_file(&mapped).expect("the link's removal");

    // The record is absent.
    short(&plain, own, "the mappings: Io(");
    short(&none, Some((other, BOOT)), "the assignment: Instance\n");
    short(
        &none,
        None,
        "the host's instance or its boot cannot be read\n",
    );
    let key_file = state.join("host.key");
    std::fs::write(&key_file, [0x43; 32]).expect("another key in the host key's file");
    short(&none, own, "the assignment: Assignment(Tag)\n");

    // An owner's directory below a drive's record binds no volume of its own, and its host holds the drive.
    let (range_files, root, range_config) = lab_host("zone-word-none-range", None);
    let drive = NvmeBinding {
        volume: "vol-0123456789abcd".into(),
        ..mapping(DeviceKind::Nvme, 0xcd01)
    };
    record(&root, Some(&drive));
    let owners = [0, 1].map(|owner| root.join(format!("owner.{owner}")));
    for owner in &owners {
        let made = DirBuilder::new().mode(0o700).create(owner);
        made.expect("an owner's directory");
        record(owner, None);
    }
    let text = std::fs::read_to_string(&range_config).expect("the configuration");
    std::fs::write(&range_config, format!("{text}owners=2\n")).expect("the count of owners");
    let range_config = range_config.to_str().expect("a path of text");
    let (status, ..) = invoked(&["init", "--config", range_config], Some(INSTANCE));
    assert_eq!(status, Some(DONE));
    let (above, below) = (root.display().to_string(), owners[0].display().to_string());
    let own_config = range_files.join("range.conf");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&own_config)
        .expect("the owner's configuration file");
    let own_text = text.replace(&format!("state={above}\n"), &format!("state={below}\n"));
    file.write_all(own_text.as_bytes())
        .expect("the configuration");
    let own_config = own_config.to_str().expect("a path of text");
    let ranged = [
        "zone-word",
        "--config",
        own_config,
        "--host",
        "12",
        "--out",
        path,
        "none",
    ];
    let above = "the state directory is an owner's below a drive's record, which binds a volume, and the \
                 word none is for a host that binds none: this host gives its word by the call without \
                 none over the drive's directory\n";
    short(&ranged, own, above);
    // Open, as for a host whose own record a person removed: with the record above removed the command sees
    // no drive, and the same call writes the word of no volume for a host that holds the drive.
    let above = kestrike::bind::mappings_path(&root);
    std::fs::remove_file(above).expect("the removal of the record above");
    let (status, ..) = invoked(&ranged, Some(INSTANCE));
    assert_eq!(status, Some(DONE));
    let word = std::fs::read(&out).expect("the word's file");
    assert_eq!((word.len(), &word[78..142]), (WORD_LEN, &[0; 64][..]));
    for dir in [files, state, range_files, root] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// The end of the line of an `init` with `none`, behind its two files.
const UNSIGNED: &str = "no assignment is signed: this host binds no volume, and init without none signs one once its mappings name the volume\n";

/// `init` with the last word `none` is the form of a host that binds no volume: over an absent record it writes
/// the principal key file and the host key, each closed to group and others, signs no assignment and says
/// both, on a host whose zone cannot be read, since it signs for none. A second call keeps both files and
/// changes no byte, over the absent record and over this host's record of this boot that binds none. Once the
/// record names the volume, `init` signs the assignment under the key that the form laid and draws no second
/// one, so the full word holds under the report key of that first key, which is the one the zone's directory
/// lists. A form that drew a key at each call, or an `init` that drew one over the key that stood, fails here.
#[test]
fn init_with_none_lays_the_host_key_and_signs_nothing_and_the_later_init_signs_under_that_key() {
    let _locks = locking();
    let (files, state, config) = lab_host("init-none", None);
    let config = config.to_str().expect("a path of text");
    let mapped = kestrike::bind::mappings_path(&state);
    let bound = {
        let lock = OwnerLock::acquire(&state).expect("the owner lock");
        lock.mappings().expect("the mappings")
    };
    std::fs::remove_file(&mapped).expect("the mappings' removal");
    let none = ["init", "--config", config, "none"];
    let own = Some((INSTANCE, BOOT));
    let unzoned = Reader(None);
    let laid = invoked_on(&none, own, &unzoned);
    let wrote = format!("init: the principal key file written, the host key written; {UNSIGNED}");
    assert_eq!(laid, (Some(DONE), wrote, String::new()));
    let loaded = Config::load(Path::new(config)).expect("the configuration");
    let principals: Vec<u32> = (loaded.clients.iter())
        .map(|client| client.principal)
        .collect();
    PrincipalKeys::load(&loaded.keys, &principals, &loaded.put)
        .expect("the key source loads the key file");
    for path in [files.join("principals.1"), state.join("host.key")] {
        let mode = std::fs::metadata(&path).expect("the file").mode() & 0o7777;
        assert_eq!(mode, 0o600, "{}", path.display());
    }
    let key = std::fs::read(state.join("host.key")).expect("the host key");
    assert_eq!(key.len(), 32);
    let unassigned = std::fs::symlink_metadata(state.join("assignment"));
    assert!(unassigned.is_err(), "no entry at the assignment's name");

    let before = snapshot([&files, &state]);
    let kept = format!("init: the principal key file kept, the host key kept; {UNSIGNED}");
    let again = (Some(DONE), kept, String::new());
    assert_eq!(invoked_on(&none, own, &unzoned), again);
    assert_eq!(snapshot([&files, &state]), before);
    record(&state, None);
    assert_eq!(invoked_on(&none, own, &unzoned), again);
    assert_eq!(
        std::fs::read(state.join("host.key")).ok(),
        Some(key.clone())
    );

    // The bind: the record names the volume, and `init` signs under the key that stands.
    std::fs::remove_file(&mapped).expect("the mappings' removal");
    bound.write(&mapped).expect("the mappings");
    let signed = "init: the principal key file kept, the host key kept, the assignment written\n";
    assert_eq!(
        invoked(&["init", "--config", config], Some(INSTANCE)),
        (Some(DONE), signed.to_owned(), String::new())
    );
    assert_eq!(
        std::fs::read(state.join("host.key")).ok(),
        Some(key.clone())
    );
    let out = files.join("word");
    let path = out.to_str().expect("a path of text");
    let line = [
        "zone-word",
        "--config",
        config,
        "--host",
        "12",
        "--out",
        path,
    ];
    let (status, ..) = invoked(&line, Some(INSTANCE));
    assert_eq!(status, Some(DONE));
    let word = std::fs::read(&out).expect("the word's file");
    let host = OwnerHost::new(12).expect("a host's number");
    let first: [u8; 32] = key.try_into().expect("a key of 32 bytes");
    let listed = Listed {
        host,
        instance: InstanceId::new(INSTANCE).expect("an instance's name"),
        key: ReportKey::derive(&first),
    };
    let zone = judge(&[&word], &[listed], ZONE);
    assert_eq!(zone.hosts(), [(host, Ok(()))]);
    assert!(zone.names(&volume(SERVED)));
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// The two the other way round: behind an `init` that signed for the volume of the record, `init` with `none`
/// is turned down and changes no byte, while the record binds the volume and behind its removal, where the
/// assignment that stands says that the host holds a volume or held one. The host key stays the one `init`
/// drew, and a further `init` keeps all three files. A form that signed nothing and still replaced the key,
/// or that took a released host for one that never held a volume, fails here.
#[test]
fn init_with_none_behind_an_init_is_turned_down_and_draws_no_second_key() {
    let _locks = locking();
    let (files, state, config) = lab_host("init-none-behind", None);
    let config = config.to_str().expect("a path of text");
    let init = ["init", "--config", config];
    let (status, ..) = invoked(&init, Some(INSTANCE));
    assert_eq!(status, Some(DONE));
    let none = ["init", "--config", config, "none"];
    let stand =
        "of the three files these stand: the principal key file, the host key, the assignment\n";
    let before = snapshot([&files, &state]);
    let bound = format!(
        "kestrike-owner: init: the mappings bind a volume, and init with none is for a host that binds \
         none: this host gets its assignment by init without none; {stand}"
    );
    assert_eq!(
        invoked(&none, Some(INSTANCE)),
        (Some(FAILED), String::new(), bound)
    );
    assert_eq!(snapshot([&files, &state]), before);
    // Released: the record is gone and the assignment stands.
    let mapped = kestrike::bind::mappings_path(&state);
    let aside = files.join("record.aside");
    std::fs::rename(&mapped, &aside).expect("the record set aside");
    let released = snapshot([&files, &state]);
    let assigned = format!(
        "kestrike-owner: init: an assignment stands, so this host holds a volume or held one, and init \
         with none signs none and replaces none; it is kept as it stands and nothing is written; {stand}"
    );
    assert_eq!(
        invoked(&none, Some(INSTANCE)),
        (Some(FAILED), String::new(), assigned)
    );
    assert_eq!(snapshot([&files, &state]), released);
    std::fs::rename(&aside, &mapped).expect("the record put back");
    assert_eq!(snapshot([&files, &state]), before);
    let kept = "init: the principal key file kept, the host key kept, the assignment kept\n";
    assert_eq!(
        invoked(&init, Some(INSTANCE)),
        (Some(DONE), kept.to_owned(), String::new())
    );
    assert_eq!(snapshot([&files, &state]), before);
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// `init` with `none` writes nothing without its ground, and each row leaves both directories byte for byte.
/// Another last word than `none`, and `none` behind `reset`, is another command line. A record that binds no
/// volume and is of another boot or another instance, a record whose text does not read and a link at the
/// record's name are turned down: none of them is an absent record. Over an absent record, a host whose
/// instance or boot cannot be read, a held lock, an entry at the assignment's name that no read would take,
/// a host key that group can read and one a byte short are turned down, the key as `init` turns it down
/// today. So is a configuration that names several owners, and an owner's directory below a drive's record,
/// which binds no volume of its own while its host holds the drive. A form that took each failed read for an
/// absent record, that skipped the record, or that drew a key over one it could not keep writes in one of
/// these rows.
#[test]
fn init_with_none_is_turned_down_without_its_ground_and_writes_nothing() {
    let _locks = locking();
    let (files, state, config) = lab_host("init-none-refused", None);
    let config_path = config.clone();
    let config = config.to_str().expect("a path of text");
    let none = ["init", "--config", config, "none"];
    let usage = "kestrike-owner: usage: kestrike-owner init --config FILE\n       kestrike-owner init --config FILE none\n       kestrike-owner reset --config FILE\n";
    let lines: [&[&str]; 5] = [
        &["init", "--config", config, "None"],
        &["init", "--config", config, "--none"],
        &["init", "--config", config, ""],
        &["init", "--config", config, "none", "none"],
        &["reset", "--config", config, "none"],
    ];
    for line in lines {
        let refused = (Some(REFUSED), String::new(), usage.to_owned());
        assert_eq!(invoked(line, Some(INSTANCE)), refused, "{line:?}");
    }
    let short = |line: &[&str], identity: Option<(&str, &str)>, reason: &str| {
        let before = snapshot([&files, &state]);
        let (status, written, err) = invoked_in(line, identity);
        assert_eq!((status, written.as_str()), (Some(FAILED), ""), "{err}");
        let told = format!("kestrike-owner: init: {reason}");
        assert!(err.starts_with(&told) && err.ends_with('\n'), "{err}");
        assert_eq!(snapshot([&files, &state]), before, "{reason}");
    };
    let own = Some((INSTANCE, BOOT));
    let nothing = "none of the three files stands\n";
    // The lock's file stands from a first acquisition on.
    drop(OwnerLock::acquire(&state).expect("the owner lock"));

    // A record that binds no volume and is not this host's from this boot.
    let mapped = kestrike::bind::mappings_path(&state);
    std::fs::remove_file(&mapped).expect("the mappings' removal");
    record(&state, None);
    let later = "6f2a9a1c-0000-4000-8000-000000000002";
    let earlier = format!("the mappings are of another boot than this one; {nothing}");
    short(&none, Some((INSTANCE, later)), &earlier);
    let other = "i-0fedcba9876543210";
    let carried = format!("the mappings are of another instance than this host; {nothing}");
    short(&none, Some((other, BOOT)), &carried);

    // A record that does not read is no absent record.
    std::fs::write(&mapped, b"no record\n").expect("a text that is no record");
    let unread = "a record that does not read is not absent";
    let text = format!("the mappings do not read (Version), and {unread}; {nothing}");
    short(&none, own, &text);
    std::fs::remove_file(&mapped).expect("the mappings' removal");
    std::os::unix::fs::symlink(files.join("nowhere"), &mapped)
        .expect("a link at the record's name");
    short(&none, own, "the mappings do not read (Io(");
    std::fs::remove_file(&mapped).expect("the link's removal");

    // The record is absent.
    short(
        &none,
        None,
        "the host's instance or its boot cannot be read\n",
    );
    let lock = OwnerLock::acquire(&state).expect("the owner lock");
    short(&none, own, "refused: the state directory's lock is held\n");
    drop(lock);
    let assignment = state.join("assignment");
    std::os::unix::fs::symlink(files.join("nowhere"), &assignment)
        .expect("a link at the assignment's name");
    let assigned = "an assignment stands, so this host holds a volume or held one, and init with none \
                    signs none and replaces none; it is kept as it stands and nothing is written; of the \
                    three files these stand: the assignment\n";
    short(&none, own, assigned);
    std::fs::remove_file(&assignment).expect("the link's removal");
    let key_file = state.join("host.key");
    let keyed = "the host key is no private file of 32 bytes; of the three files these stand: the host key\n";
    for (bytes, mode) in [(&[0x43; 32][..], 0o640), (&[0x43; 31][..], 0o600)] {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&key_file)
            .expect("the host key's file");
        file.write_all(bytes).expect("the key's bytes");
        drop(file);
        let open = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(&key_file, open).expect("the key's mode");
        short(&none, own, keyed);
        std::fs::remove_file(&key_file).expect("the key's removal");
    }

    // Several owners: the form lays one owner's key.
    let text = std::fs::read_to_string(&config_path).expect("the configuration");
    let owners = [0, 1].map(|owner| state.join(format!("owner.{owner}")));
    for owner in &owners {
        let made = DirBuilder::new().mode(0o700).create(owner);
        made.expect("an owner's directory");
    }
    let several = files.join("several.conf");
    crate::run::tests::private(&several, &format!("{text}owners=2\n"));
    let several = several.to_str().expect("a path of text");
    let ranges = format!(
        "the configuration names several owners, and init with none lays the host key of a host whose \
         one owner binds no volume; {nothing}"
    );
    short(&["init", "--config", several, "none"], own, &ranges);

    // An owner's directory below a drive's record.
    let drive = NvmeBinding {
        volume: "vol-0123456789abcd".into(),
        ..mapping(DeviceKind::Nvme, 0xcd01)
    };
    record(&state, Some(&drive));
    record(&owners[0], None);
    let (above, below) = (state.display().to_string(), owners[0].display().to_string());
    let ranged = files.join("range.conf");
    let own_text = text.replace(&format!("state={above}\n"), &format!("state={below}\n"));
    assert_ne!(
        own_text, text,
        "the owner's directory is the configuration's state"
    );
    crate::run::tests::private(&ranged, &own_text);
    let ranged = ranged.to_str().expect("a path of text");
    let below = format!(
        "the state directory is an owner's below a drive's record, which binds a volume, and init with \
         none is for a host that binds none; {nothing}"
    );
    short(&["init", "--config", ranged, "none"], own, &below);
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// Over a state directory that holds the host key alone, as `init` with `none` leaves it, a `reset` keeps the
/// key and removes no entry, and `retire` and `abandon` end at the assignment's read, which finds none, and
/// open no store. Each leaves the key's bytes as the form wrote them. A form that left an assignment of any
/// kind behind, which an act would then verify, fails here.
#[test]
fn a_reset_and_the_act_words_over_a_host_key_alone_keep_the_key_and_open_no_store() {
    let _locks = locking();
    let (files, state, config) = lab_host("init-none-acts", None);
    let config = config.to_str().expect("a path of text");
    let mapped = kestrike::bind::mappings_path(&state);
    std::fs::remove_file(&mapped).expect("the mappings' removal");
    let laid = invoked(&["init", "--config", config, "none"], Some(INSTANCE));
    let wrote = format!("init: the principal key file written, the host key written; {UNSIGNED}");
    assert_eq!(laid, (Some(DONE), wrote, String::new()));
    let before = snapshot([&files, &state]);
    let store = state.join(kestrike::soak::STORE_DIR);
    let acts: [&[&str]; 2] = [
        &[
            "retire", "--config", config, "--shard", "1", "--volume", STRAY,
        ],
        &[
            "abandon", "--config", config, "--shard", "1", "--volume", MADE, "--others", "0",
        ],
    ];
    for line in acts {
        let unassigned = format!(
            "kestrike-owner: {}: the assignment: Assignment(Length)\n",
            line[0]
        );
        assert_eq!(
            invoked(line, Some(INSTANCE)),
            (Some(FAILED), String::new(), unassigned)
        );
        assert!(!store.exists(), "an absent assignment opens no store");
        assert_eq!(snapshot([&files, &state]), before);
    }
    let emptied = "reset: 0 entries removed\n".to_owned();
    assert_eq!(
        invoked(&["reset", "--config", config], Some(INSTANCE)),
        (Some(DONE), emptied, String::new())
    );
    // A reset makes the store's directory, as over every state directory, and seeds nothing in it.
    let mut behind = snapshot([&files, &state]);
    behind.retain(|(path, ..)| *path != store);
    assert_eq!(behind, before);
    let seeded = std::fs::read_dir(&store).expect("the store directory");
    assert_eq!(seeded.count(), 0);
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// KEY-AHEAD: over a state directory that holds a host key and no assignment, as `init` with `none` leaves
/// it, `zone-word` with `none` writes the word of no volume on the host key, the instance the host shows and
/// the zone its metadata names, and its line says that no assignment stands. The zone's judgment takes the
/// word for the host's number under the report key of that host key, and it names no volume. The assignment
/// is absent by its read and by a look at its name, and by nothing else: a link at the name and bytes that
/// verify under no key are turned down as an assignment that does not read, as they were. A host whose zone
/// cannot be read, a host key that group can read and a call without `none` get no word. A state directory
/// copied from another host gives no word that a zone takes: on the second host the word names the instance
/// that host shows under the first host's key, so under the first host's number the judgment reads
/// `Instance`, and under the second host's own number, listed with its own key, `Seal`. A maker that took the
/// instance from anything but the running host, or that read each failed read as no assignment, fails here.
#[test]
fn the_word_zone_word_with_none_rests_on_the_host_key_alone_where_no_assignment_stands() {
    let _locks = locking();
    let (files, state, config) = lab_host("zone-word-key-ahead", None);
    let config = config.to_str().expect("a path of text");
    let mapped = kestrike::bind::mappings_path(&state);
    std::fs::remove_file(&mapped).expect("the mappings' removal");
    let (status, ..) = invoked(&["init", "--config", config, "none"], Some(INSTANCE));
    assert_eq!(status, Some(DONE));
    let out = files.join("word");
    let path = out.to_str().expect("a path of text");
    let plain = [
        "zone-word",
        "--config",
        config,
        "--host",
        "12",
        "--out",
        path,
    ];
    let none = [&plain[..], &["none"]].concat();
    let own = Some((INSTANCE, BOOT));
    let short = |line: &[&str], metadata: &dyn Metadata, reason: &str| {
        let before = snapshot([&files, &state]);
        let (status, written, err) = invoked_on(line, own, metadata);
        assert_eq!((status, written.as_str()), (Some(FAILED), ""), "{err}");
        let told = format!("kestrike-owner: zone-word: {reason}");
        assert!(err.starts_with(&told) && err.ends_with('\n'), "{err}");
        assert!(!out.exists(), "{reason}");
        assert_eq!(snapshot([&files, &state]), before, "{reason}");
    };
    let zoned = Reader(Some(ZONE));
    short(&plain, &zoned, "the mappings: Io(");
    let unzoned = "no assignment stands, and the host's zone cannot be read\n";
    short(&none, &Reader(None), unzoned);
    short(&none, &Reader(Some("no zone")), unzoned);

    // An entry at the assignment's name is no absent assignment.
    let assignment = state.join("assignment");
    std::os::unix::fs::symlink(files.join("nowhere"), &assignment)
        .expect("a link at the assignment's name");
    short(&none, &zoned, "the assignment: Assignment(Length)\n");
    std::fs::remove_file(&assignment).expect("the link's removal");
    crate::run::tests::private(&assignment, &"\0".repeat(assignment::ASSIGNMENT_BYTES));
    short(&none, &zoned, "the assignment: Assignment(");
    std::fs::remove_file(&assignment).expect("the bytes' removal");
    let key_file = state.join("host.key");
    let closed = std::fs::Permissions::from_mode(0o600);
    let open = std::fs::Permissions::from_mode(0o640);
    std::fs::set_permissions(&key_file, open).expect("the key's mode");
    short(&none, &zoned, "the assignment: HostKey\n");
    std::fs::set_permissions(&key_file, closed).expect("the key's mode");

    let before = snapshot([&state, &state]);
    let done = format!(
        "zone-word: the word of host 12 is written to {path}: it states that this host binds no volume, \
         on its host key, the instance it shows and the zone its metadata names: no assignment stands\n"
    );
    assert_eq!(
        invoked(&none, Some(INSTANCE)),
        (Some(DONE), done, String::new())
    );
    assert_eq!(snapshot([&state, &state]), before);
    let word = std::fs::read(&out).expect("the word's file");
    assert_eq!(word.len(), WORD_LEN);
    let field = |text: &str| {
        let mut field = text.as_bytes().to_vec();
        field.resize(64, 0);
        field
    };
    assert_eq!(word[14..78], field(INSTANCE)[..], "the instance's field");
    assert_eq!(word[78..142], [0; 64], "the volume's field");
    assert_eq!(word[142..206], field(ZONE)[..], "the zone's field");
    let host = |number| OwnerHost::new(number).expect("a host's number");
    let listed = |number, instance: &str, key: &[u8; 32]| Listed {
        host: host(number),
        instance: InstanceId::new(instance).expect("an instance's name"),
        key: ReportKey::derive(key),
    };
    let key = std::fs::read(&key_file).expect("the host key");
    let key: [u8; 32] = key.try_into().expect("a key of 32 bytes");
    let zone = judge(&[&word], &[listed(12, INSTANCE, &key)], ZONE);
    assert_eq!(zone.hosts(), [(host(12), Ok(()))]);
    assert!(zone.holds() && !zone.names(&volume(SERVED)));

    // The state directory's key carried to a second host, which shows another instance.
    let other = "i-0fedcba9876543210";
    let (copied_files, copied_state, copied_config) = lab_host("zone-word-key-copied", None);
    let copied_config = copied_config.to_str().expect("a path of text");
    let copied_mapped = kestrike::bind::mappings_path(&copied_state);
    std::fs::remove_file(&copied_mapped).expect("the mappings' removal");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(copied_state.join("host.key"))
        .expect("the copied host key's file");
    file.write_all(&key).expect("the key's bytes");
    drop(file);
    let kept = format!("init: the principal key file written, the host key kept; {UNSIGNED}");
    assert_eq!(
        invoked(&["init", "--config", copied_config, "none"], Some(other)),
        (Some(DONE), kept, String::new())
    );
    let copied_out = copied_files.join("word");
    let line = [
        "zone-word",
        "--config",
        copied_config,
        "--host",
        "12",
        "--out",
        copied_out.to_str().expect("a path of text"),
        "none",
    ];
    let (status, ..) = invoked(&line, Some(other));
    assert_eq!(status, Some(DONE));
    let copied = std::fs::read(&copied_out).expect("the word's file");
    assert_eq!(copied[14..78], field(other)[..], "the instance's field");
    let zone = judge(&[&copied], &[listed(12, INSTANCE, &key)], ZONE);
    assert_eq!(zone.hosts(), [(host(12), Err(Unheld::Instance))]);
    let zone = judge(&[&copied], &[listed(12, other, &KEY)], ZONE);
    assert_eq!(zone.hosts(), [(host(12), Err(Unheld::Seal))]);
    for dir in [files, state, copied_files, copied_state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

#[test]
fn an_act_s_report_gives_an_open_outcome_and_a_refused_line_statuses_of_their_own() {
    let host = Host::system();
    let mut full = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .expect("the full device");
    let (reader, mut gone) = io::pipe().expect("a pipe");
    drop(reader);
    let at = |number| Version::new(number).expect("a version");
    let touched = |read, written| {
        let read = at(read);
        Some(Touched { read, written })
    };
    let settled = |end, written| Act {
        noted: Noted {
            volume: touched(1, Written::At(at(2))),
            shard: touched(7, written),
            ..Noted::default()
        },
        found: None,
        left: None,
        end,
    };
    let lost = Err(ReconcileError::Store(StoreError::Unknown));
    let open = settled(lost, Written::Unknown);
    let committed = settled(Ok(()), Written::At(at(8)));
    let reported = |out: &mut dyn Write, asked, act: &Act| {
        let mut err = Vec::new();
        let mut lab = Lab {
            host: &host,
            built: &simulated,
            identity: &|| None,
            metadata: &Reader(None),
            out,
            err: &mut err,
        };
        let status = lab.reported("retire", asked, act);
        (status, String::from_utf8(err).expect("text"))
    };
    let mut out = Vec::new();
    let told = "kestrike-owner: retire: unknown Store(Unknown), sent once: volume record read at 1, written at 2; shard record read at 7, its write unknown\n";
    assert_eq!(
        reported(&mut out, Asked::Retire, &open),
        (UNKNOWN, told.to_owned())
    );
    let page = Act {
        noted: Noted {
            page: touched(5, Written::Unknown),
            receipt: touched(1, Written::No),
            ..committed.noted
        },
        ..open
    };
    let told = "kestrike-owner: retire: unknown Store(Unknown), sent once: volume record read at 1, written at 2; shard record read at 7, written at 8; page 0 read at 5, its write unknown; receipt read at 1, not written\n";
    assert_eq!(
        reported(&mut out, Asked::Abandon(1), &page),
        (UNKNOWN, told.to_owned())
    );
    assert_eq!(out, b"");
    let retired = Act {
        noted: Noted {
            volume: touched(2, Written::No),
            shard: touched(7, Written::No),
            ..Noted::default()
        },
        ..committed.clone()
    };
    let told = "retire: already retired: volume record read at 2, already retired; shard record read at 7, not written\n";
    assert_eq!(
        reported(&mut out, Asked::Retire, &retired),
        (DONE, String::new())
    );
    assert_eq!(out, told.as_bytes());
    for refusing in [&mut full as &mut dyn Write, &mut gone] {
        let (status, err) = reported(refusing, Asked::Retire, &committed);
        assert_eq!(status, UNWRITTEN);
        let opening = "kestrike-owner: retire: standard output refused the line: ";
        assert!(err.starts_with(opening), "{err}");
        assert!(err.ends_with("written at 8\n"), "{err}");
    }
    let taken = crate::run::ENDS.map(|(_, status, _)| status);
    assert!(!taken.contains(&UNKNOWN));
}

/// Whether `text` is 64 lowercase hexadecimal digits, the form of a patch set's digest.
fn digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// The pair of the item the kernel crate's `native` module holds, the text `main` writes behind the lab
/// line's words, states in the first place the patch set's digest that the linked install's build record
/// states, in quotes or as `null` where the build handed none on, and in the second the digest of the patch
/// set the build read, with no space. Each digest the item holds is 64 lowercase hexadecimal digits: a lab build whose item
/// held another text in a digest's place fails here, where the kernel crate's own case of the item runs in
/// the default build and holds it to no form. The expected text is put together here, member by member,
/// from the item, so a renderer that wrote this build's own two digests otherwise than every other pair,
/// `null` for an install's digest that equals the commit's among them, fails here on a build whose two
/// digests are one, where the next case's two digests differ.
#[test]
fn the_pair_of_this_build_s_two_digests_states_each_in_its_place_and_form() {
    let (install, commit) = kestrike::native::PATCHES;
    assert!(digest(commit), "{commit}");
    let install = match install {
        Some(install) => {
            assert!(digest(install), "{install}");
            format!("\"{install}\"")
        }
        None => "null".to_owned(),
    };
    assert_eq!(
        pair(kestrike::native::PATCHES),
        ["{\"install\":", &install, ",\"commit\":\"", commit, "\"}"].concat()
    );
}

/// With no digest of the install handed on, the pair reads `null`, with no quotes, in the install's place
/// beside the commit's digest. The second pair holds two digests that differ: a renderer that wrote the
/// commit's digest in both places, or the install's behind the commit's, gives the first case its expected
/// text on a build whose two digests are one, and fails here.
#[test]
fn the_pair_reads_null_for_an_install_that_gave_no_digest_beside_the_commit_s_digest() {
    let (install, commit) = ("0f".repeat(32), "a5".repeat(32));
    assert_eq!(
        pair((None, &commit)),
        format!(r#"{{"install":null,"commit":"{commit}"}}"#)
    );
    assert_eq!(
        pair((Some(&install), &commit)),
        format!(r#"{{"install":"{install}","commit":"{commit}"}}"#)
    );
}

/// The word `format-set` answers with what its word returns, called once: [`DONE`] for a word that printed
/// its set and [`REFUSED`] for one that printed none. The text the kernel crate writes for the SHA-256 of
/// this process's executable, computed here from the bytes of the file the kernel names, opens with the form
/// line and that digest's line ahead of 26 rows and reads back, through the kernel crate's reader of one set,
/// as that digest and the set the build declares. With a word behind `format-set` the word answers nothing
/// and prints nothing, so the binary refuses that invocation as it refuses every other.
///
/// The case checks the dispatch and the serialization: the word it hands over is a callback of its own, which
/// writes the text for a digest the case computed, so no production read of the executable's digest runs
/// here and no lab binary is started. The cases of the four programs that print through the kernel crate's
/// word hold that read, each over its built program.
#[test]
fn format_set_prints_this_build_s_digest_and_declared_set_and_answers_no_word_behind_it() {
    use kestrike::failover::rollout::FormatSet;
    use kestrike::version::{Declared, set_text};
    use sha2::{Digest, Sha256};

    let executable = std::fs::read("/proc/self/exe").expect("this process's executable");
    let digest: [u8; 32] = Sha256::digest(&executable).into();
    let mut printed = Vec::new();
    let word = || {
        printed.push(set_text(&digest));
        DONE
    };
    assert_eq!(format_set(std::iter::empty(), word), Some(DONE));
    assert_eq!(format_set(std::iter::empty(), || REFUSED), Some(REFUSED));
    let [set] = printed.as_slice() else {
        panic!("the word is called once: {printed:?}");
    };
    let hexadecimal: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    let mut lines = set.lines();
    assert_eq!(lines.next(), Some("format-set=1"));
    assert_eq!(
        lines.next(),
        Some(format!("executable-sha256={hexadecimal}").as_str())
    );
    assert_eq!(lines.count(), 26);
    let set = Declared::read(set).map(|declared| (declared.digest, declared.set));
    assert_eq!(set, Ok((digest, FormatSet::current())));
    let behind = [OsString::from("--config")].into_iter();
    let unanswered = format_set(behind, || panic!("a word behind format-set prints nothing"));
    assert_eq!(unanswered, None);
}
