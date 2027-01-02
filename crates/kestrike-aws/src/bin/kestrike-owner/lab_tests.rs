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

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{DirBuilder, File};
use std::io::{self, ErrorKind, Read, Write};
use std::num::NonZeroU32;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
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
    CreationSource, Host as OwnerHost, Layout, Lineage, Namespace, Reach, Record, ShardRecord,
    VolumeId, VolumeRecord, VolumeState,
};
use kestrike::failover::single_reach::SingleReachCheck;
use kestrike::host::config::{Client, ClockSource, Config, RESERVATION_COMMANDS};
use kestrike::host::duties::Periods;
use kestrike::host::keys::PrincipalKeys;
use kestrike::host::lab::{
    LabListing, LabStop, lab_clock, lab_layout, lab_seed, lab_store, lab_unlocked_assignment,
};
use kestrike::host::plan::Plan;
use kestrike::host::{BuiltElsewhere, BuiltHere, HostGate, LabQualification};
use kestrike::net::ownership::{Shard, ShardGeneration};
use kestrike::storage::portable::{ClockScale, Trust};
use kestrike::storage::store::dynamo::{Dynamo, Exchange, Fault};
use kestrike::storage::store::{
    FileLog, Item, Key, Outcome, Store, StoreError, Version, Watermark, Write as StoreWrite,
};
use kestrike::storage::{CpuSet, OpenReason, ReservationLimits};

use super::lab::acts::{Asked, UNKNOWN, UNWRITTEN};
use super::lab::{DONE, FAILED, Lab, REFUSED, format_set, pair};
use super::nominate::Nominate;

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
        endpoint: 9,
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
        table: "kestrike-lab".to_owned(),
        region: "us-east-1".to_owned(),
        host: OwnerHost::new(7).expect("a host number"),
        store_request_deadline_us: 4_000,
        hosts: vec![(
            OwnerHost::new(7).expect("a host number"),
            InstanceId::new(attachment).expect("an instance ID"),
        )],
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

/// What a row's state directory records ahead of the store session's open.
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

/// The most bytes [`read_own`] takes of a file: the store session's watermark log and the fixture's own
/// files are a few hundred bytes.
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

/// The fixture's own rules, which the cases rest on. The scratch base is the home where it is absolute and
/// the package's directory otherwise. Two calls of [`state_dir`] for one row give two directories, and the
/// second call and its directory's removal leave a file of the first as it was. [`own_file`] takes a regular
/// file with one link and refuses a link to it, the file once it has a second name, a directory and an
/// absent name, and [`read_own`] reads the file's bytes and opens neither a link to it nor the file once it
/// has a second name, nor a FIFO, which an open would wait on and whose name here is no UTF-8 text, and reads
/// no file past its bound.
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
    let kept = Some(b"kept".to_vec());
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

/// The refusal of a single-reach mapping, which the store session's case expects.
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

/// The store's double of the binary's cases: an exchange over a table the case keeps a handle to, in memory.
/// It applies each conditional write as the table does, a create only where the key holds no item and an
/// exact write only at the version it expects, and counts the reads and the writes it was sent. A table that
/// is away fails each call as one whose request may have been sent.
#[derive(Clone, Default)]
pub(crate) struct Tabled(Arc<Mutex<Rows>>);

/// What a [`Tabled`] holds: its items by key, the reads and the writes it was sent, the opens a word asked
/// of it ([`opened`]), whether it is away, and whether its open is refused.
#[derive(Default)]
struct Rows {
    items: BTreeMap<String, Item>,
    calls: (usize, usize),
    opens: usize,
    away: bool,
    shut: bool,
}

impl Tabled {
    fn rows(&self) -> std::sync::MutexGuard<'_, Rows> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The table's keys, in order.
    pub(crate) fn keys(&self) -> Vec<String> {
        self.rows().items.keys().cloned().collect()
    }

    /// The reads and the writes the table was sent.
    pub(crate) fn calls(&self) -> (usize, usize) {
        self.rows().calls
    }

    /// The opens a word asked of the table, refused ones among them.
    pub(crate) fn opens(&self) -> usize {
        self.rows().opens
    }

    /// Sets whether the table is away, and whether its open is refused ([`opened`]).
    pub(crate) fn set_away(&self, away: bool, shut: bool) {
        let mut rows = self.rows();
        (rows.away, rows.shut) = (away, shut);
    }
}

impl Exchange for Tabled {
    fn get(&mut self, key: &str) -> Result<Option<Item>, Fault> {
        let mut rows = self.rows();
        rows.calls.0 += 1;
        match rows.away {
            true => Err(Fault::Transport),
            false => Ok(rows.items.get(key).cloned()),
        }
    }

    fn write(&mut self, key: &str, write: &StoreWrite) -> Result<Version, Fault> {
        let mut rows = self.rows();
        rows.calls.1 += 1;
        if rows.away {
            return Err(Fault::Transport);
        }
        let held = rows.items.get(key).map(|item| item.version);
        let (version, value) = match (write, held) {
            (StoreWrite::Create(value), None) => (Version::FIRST, value),
            (StoreWrite::Exact { expect, value }, Some(held)) if held == *expect => (
                expect.next().expect("a version below the type's top"),
                value,
            ),
            _ => return Err(Fault::Error("ConditionalCheckFailedException".into())),
        };
        let value = value.clone();
        rows.items.insert(key.to_owned(), Item { version, value });
        Ok(version)
    }

    fn namespace(&self) -> Namespace {
        Namespace::new([7; 16]).expect("a namespace")
    }

    // The double states the request deadline of the lab host's configuration, as the table's client states
    // the one it was built with.
    fn request_us(&self) -> Option<u64> {
        Some(4_000)
    }
}

/// The table of the cell whose owner host keeps `state` as its state directory: one table a state directory
/// for the test process's life, so each open of a case's store reaches the rows an earlier open left, as
/// each open of a cell's table does.
pub(crate) fn tabled(state: &Path) -> Tabled {
    static TABLES: Mutex<BTreeMap<PathBuf, Tabled>> = Mutex::new(BTreeMap::new());
    let mut tables = TABLES.lock().unwrap_or_else(PoisonError::into_inner);
    tables.entry(state.to_owned()).or_default().clone()
}

/// The words the double's open refuses with, for a table that is shut.
pub(crate) const SHUT: &str = "the table kestrike-lab in us-east-1: the double's open is refused";

/// The open of the store the cases give a word in the place of the table's: the store over the table of
/// the configuration's state directory ([`tabled`]), with no request sent, or [`SHUT`] for a table whose
/// open is refused. The table counts each call.
pub(crate) fn opened(config: &Config) -> Result<Dynamo<Tabled>, String> {
    let table = tabled(&config.state);
    let shut = {
        let mut rows = table.rows();
        rows.opens += 1;
        rows.shut
    };
    match shut {
        true => Err(SHUT.to_owned()),
        false => Ok(Dynamo(table)),
    }
}

/// Leaves the table of the cell of the configuration at `config` as a cycle's start leaves it for a plan:
/// empty but for the record of the volume its state directory's mappings name, with the layout a start
/// plans from that configuration and those mappings for a volume with no record. It writes the table
/// alone, and nothing of the state directory, so a case that compares the directory's entries can call it
/// first; a case that changes the mappings calls it again.
pub(crate) fn seed_table(config: &Path) {
    let loaded = Config::load(config).expect("the lab configuration loads");
    let mappings = Mappings::ruled_at(&loaded.state).expect("the mappings");
    let nvme = mappings.nvme.expect("a mapped volume");
    tabled(&loaded.state).rows().items.clear();
    seed_drive(config, &nvme);
}

/// Adds to the table of the cell of the configuration at `config` the record of `nvme`'s volume, with the
/// layout a start plans from that configuration for `nvme` where the volume has no record.
pub(crate) fn seed_drive(config: &Path, nvme: &NvmeBinding) {
    let loaded = Config::load(config).expect("the lab configuration loads");
    let cpus = CpuSet::current().expect("the thread's affinity mask");
    let plan = Plan::starting(&loaded, cpus, Some(nvme)).expect("the configuration's plan");
    seed_volume(&loaded.state, nvme, plan.layout());
}

/// Adds to the table of the cell of the state directory `state` the record of `nvme`'s volume with `layout`.
pub(crate) fn seed_volume(state: &Path, nvme: &NvmeBinding, layout: Layout) {
    let held = VolumeRecord {
        volume: VolumeId::new(&nvme.volume).expect("a volume ID"),
        state: VolumeState::Active,
        source: CreationSource::Provisioned,
        lineage: Lineage::None,
        modification: None,
        layout,
        next: 0,
        forced: false,
        fence: 0,
        pairs: Vec::new(),
        events: Vec::new(),
        shard: Some(Shard::new(1).expect("a shard")),
    };
    let (key, value) = (Key::Volume(held.volume), held.encode());
    let created = Dynamo(tabled(state)).write(&key, &StoreWrite::Create(value));
    assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
}

/// The layout the cases seed a volume's record with.
pub(crate) fn seed_layout() -> Layout {
    Layout {
        units: 64,
        slots: 3,
        slot_units: 3,
        entries: 64,
    }
}

/// The host number and the instance the lab host's configuration names as its own.
fn own_host() -> (OwnerHost, InstanceId) {
    let host = OwnerHost::new(7).expect("a host number");
    (host, InstanceId::new(INSTANCE).expect("an instance ID"))
}

/// The line of a seed over the lab host's volume: host 7 as the owner, and one coverage page for four
/// intervals of each of 1,024 keys. The page's cap is worked by hand: a page's fixed part is 19 bytes, its
/// four-byte magic, its two-byte version, its eight-byte fence, one byte and its four-byte count. The keys'
/// 4,096 entries stand at three quarters of the page's, so the page takes 16,384 / 3 rounded up, 5,462
/// entries of 48 bytes each, and the cap is 19 + 262,176 = 262,195 bytes, inside the 409,600 the store
/// takes of one item.
pub(crate) const SEEDED: &str = "shard 1 at version 1 names host 7 owner of volume vol-0123456789abcdef0; \
                                 coverage pages: 1 of 262195 bytes";

/// What a seed's line ends with over a shard record that its create found behind one bump.
const FOUND: &str = "; the create found this record, which reads E = 1, and the seed created none";

/// The refusal of an open over a state directory that holds no watermark log.
const UNSEEDED: &str = "owner store: the state directory holds no watermark log, and an open records none: a \
                        reset records it (`reset --config FILE`), and a log that stood and is gone is a \
                        lost log, behind which the cycle starts again at a reset";

/// Writes the watermark log's first record in `state`, as the last act of a reset does, for a case that
/// seeds or opens through the door with no `reset` ahead of it, and returns the log's bytes: the library's
/// own first record of a log, which no word of the binary wrote.
fn first_log(state: &Path) -> Vec<u8> {
    let log = state.join("watermark");
    let recorded = FileLog::new(log.clone()).and_then(|mut log| log.seed());
    recorded.expect("the watermark log's first record");
    read_own(&log).expect("the fixture's own log")
}

/// The watermark the log at `log` holds, with that file's links, by the library's own load of a log.
fn looked(log: &Path) -> Result<(Watermark, u64), String> {
    let log = FileLog::new(log.to_owned());
    let looked = log.and_then(|log| log.looked());
    looked.map_err(|error| error.to_string())
}

/// Adds one attempt to the record of shard 1 in `table`, as a session's bump does, and returns the version
/// the write committed.
fn bumped(table: &Tabled) -> u64 {
    let mut store = Dynamo(table.clone());
    let key = Key::Shard(shard(1));
    let held = store
        .read(&key)
        .expect("a read")
        .expect("the shard's record");
    let mut record = ShardRecord::decode(&held.value).expect("a shard record");
    record.attempts += 1;
    let bump = StoreWrite::Exact {
        expect: held.version,
        value: record.encode(),
    };
    match store.write(&key, &bump) {
        Outcome::Committed(version) => version.get(),
        other => panic!("the bump: {other:?}"),
    }
}

/// Bytes no watermark log decodes from.
const DAMAGED: &[u8] = b"damaged";

/// The least time of a store call that the session's case hands the door: long beside a read of the
/// double with its log's write, which takes well under a tenth of it.
const PACE: Duration = Duration::from_millis(300);

/// The lab door's store session over the store its caller built, here the double over a table of the row's
/// own. A mapping of a single reach, one the driver does not attach and one the locked directory does not
/// record are each refused by the open and by the seed alike, ahead of the log and of the store: the state
/// directory holds no watermark log, and the table was sent no write and the one read of the row's own
/// layout read alone. Over the shared mapping an open and a seed ahead of the log's first record are each
/// refused, since neither records a watermark, and leave no log; behind that record, which a reset writes
/// ([`first_log`]), the seed prints its line ([`SEEDED`]) and leaves the volume's record, the shard's and
/// its one coverage page in the table; the layout read
/// answers the seeded layout; the open returns a client, which a lane thread of a scope the lock outlives
/// owns while the view it returned reads the directory's record, and names shard 1; a second open leaves the
/// log's bytes and the table as they stood, its reads counted with its writes; a second seed over the
/// standing records, behind a bump of the shard's record, states that record at version 2 and creates and
/// writes no record, where a seed that printed a constant version states version 1; an empty staging entry
/// of the log stands behind each refused mapping's open and seed, which a sweep ahead of the mapping check
/// would remove, and the recorded mapping's open sweeps it; a session opened with a pace of [`PACE`] takes
/// that long or longer for one read of the shard's record, and of five reads of a session opened with none
/// the fastest answers sooner, so a door that dropped the pace it was handed, or paced every session,
/// fails, and one read that a loaded host stalls does not; and an
/// open over a damaged log is refused and leaves its bytes. The case reads and damages the log by its name
/// only where a look taken anew finds the fixture's own regular file there ([`read_own`], [`own_file`]);
/// [`fixture_rules`] holds the fixture's helpers to their own rules first.
#[test]
fn the_lab_store_session_refuses_each_unserved_mapping_ahead_of_the_log_and_opens_behind_its_seed()
{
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
            "owner store: the mappings of the locked state directory record another binding"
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
        let table = Tabled::default();
        let store = || Dynamo(table.clone());
        let (log, staged) = (state.join("watermark"), state.join("watermark.tmp"));
        std::fs::write(&staged, b"").expect("the log's staging entry");
        let seed = (seed_layout(), 1024);
        let unseeded = lab_store(&mut lock, &nvme, store(), 0).map(drop);
        // Read right behind the first turned-down open, so that a sweep by a later open or seed is not
        // taken for this one's.
        let swept = !staged.exists();
        let unsown = lab_seed(&mut lock, &nvme, store(), own_host(), seed);
        let early = (read_own(&log), table.calls());
        if refusal.is_none() {
            first_log(&state);
        }
        let seeded = lab_seed(&mut lock, &nvme, store(), own_host(), seed);
        let layout = lab_layout(&mut store(), &nvme);
        // The view the open returns reads the directory's record while the client lives: a lane thread of a
        // scope the lock outlives owns the client until the caller's read is done, which the closed channel
        // tells it.
        let first =
            lab_store(&mut lock, &nvme, store(), 0).map(|(view, client, (shard, swept))| {
                std::thread::scope(|lanes| {
                    let (done, read_done) = std::sync::mpsc::channel::<()>();
                    let lane = lanes.spawn(move || {
                        let _ = read_done.recv();
                        drop(client);
                    });
                    let read = view.mappings().ok().and_then(|mappings| mappings.nvme);
                    drop(done);
                    lane.join().expect("the lane's thread");
                    (read, shard.get(), swept.len())
                })
            });
        let written = (read_own(&log), table.keys(), table.calls());
        let second = lab_store(&mut lock, &nvme, store(), 0).map(drop);
        let reopened = (read_own(&log), table.keys(), table.calls());
        // A session's bump stands between the two seeds, so the second seed's line states version 2.
        let version = refusal.is_none().then(|| bumped(&table));
        let writes = table.calls().1;
        let again = lab_seed(&mut lock, &nvme, store(), own_host(), seed);
        let kept = (table.keys(), table.calls().1 - writes);
        // STORE-PACED: a session opened with a pace of 300 ms takes that long or longer for its one read of
        // the shard's record, and of five reads of a session opened with none the fastest answers sooner:
        // one read that a loaded host stalls past the pace fails no case, and a door that paces every
        // session holds each of the five.
        let paced = |lock: &mut OwnerLock, least: Duration, reads: usize| {
            let opened = lab_store(lock, &nvme, store(), least.as_micros() as u64);
            opened.map(|(_, mut client, (shard, _))| {
                let timed = (0..reads).map(|_| {
                    let began = Instant::now();
                    let read = client.read::<ShardRecord>(Key::Shard(shard)).is_ok();
                    (read, began.elapsed())
                });
                let timed: Vec<(bool, Duration)> = timed.collect();
                let fastest = timed.iter().map(|(_, took)| *took).min();
                (
                    timed.iter().all(|(read, _)| *read),
                    fastest.is_some_and(|took| took >= PACE),
                )
            })
        };
        let pace = refusal.is_none().then(|| {
            let held = paced(&mut lock, PACE, 1);
            (held, paced(&mut lock, Duration::ZERO, 5))
        });
        // The log is damaged only where the row's opens returned clients and a look taken anew finds the
        // fixture's own file at its name.
        let admitted = refusal.is_none() && first.is_ok() && second.is_ok() && own_file(&log);
        let damaged = admitted.then(|| {
            std::fs::write(&log, DAMAGED).expect("the fixture's own file");
            lab_store(&mut lock, &nvme, store(), 0).map(drop)
        });
        let left = read_own(&log);
        drop(lock);
        std::fs::remove_dir_all(&state).expect("the state directory's removal");
        let Some(text) = refusal else {
            assert_eq!(unseeded, Err(UNSEEDED.to_owned()), "{row}");
            assert_eq!(unsown, Err(UNSEEDED.to_owned()), "{row}: a seed");
            let ahead = "an open and a seed ahead of the log's first record";
            assert_eq!(early, (None, (0, 0)), "{row}: {ahead}");
            assert_eq!(seeded, Ok(SEEDED.to_owned()), "{row}");
            assert_eq!(layout, Ok(Some(seed_layout())), "{row}");
            assert_eq!(first, Ok((Some(nvme), 1, 0)), "{row}");
            let keys = ["page#1#0", "shard#1", "volume#vol-0123456789abcdef0"];
            assert!(
                written.0.is_some(),
                "{row}: the log is the fixture's own file"
            );
            assert_eq!(written.1, keys, "{row}: the seed's records");
            assert_eq!(second, Ok(()), "{row}: a second open");
            assert_eq!(
                reopened, written,
                "{row}: it changes neither the log nor the table"
            );
            assert_eq!(version, Some(2), "{row}: the bump between the seeds");
            let second = SEEDED.replace("at version 1", "at version 2") + FOUND;
            assert_eq!(again, Ok(second), "{row}: a second seed");
            assert_eq!(
                kept,
                (written.1, 0),
                "{row}: it creates and writes no record"
            );
            assert!(
                swept,
                "{row}: the recorded mapping's open sweeps the log's staging entry"
            );
            assert_eq!(
                pace,
                Some((Ok((true, true)), Ok((true, false)))),
                "{row}: a read of a session with a pace, and the fastest of five of one with none"
            );
            let unread = damaged
                .expect("an admitted row")
                .expect_err("a damaged log");
            assert_eq!(
                unread, "owner store: the watermark log: invalid data",
                "{row}"
            );
            assert_eq!(
                left.as_deref(),
                Some(DAMAGED),
                "{row}: the refused open's bytes"
            );
            continue;
        };
        assert_eq!(unseeded, Err(text.clone()), "{row}: the open");
        assert_eq!(seeded, Err(text.clone()), "{row}: the seed");
        assert_eq!(
            first.map(drop),
            Err(text),
            "{row}: the open behind the refused seed"
        );
        assert_eq!(
            layout,
            Ok(None),
            "{row}: the layout read reads the store alone"
        );
        assert_eq!(
            (written.0, written.1, table.calls()),
            (None, Vec::new(), (1, 0)),
            "{row}: the refusals stand ahead of the log and of the store"
        );
        assert!(
            !swept,
            "{row}: a refused mapping sweeps no staging entry of the log"
        );
    }
}

/// The table's own open refuses, ahead of every request, a configuration the store client's own takes no
/// endpoint or deadline from: a Region outside the form of a Region's label, a request deadline of zero,
/// and one at the class's short deadline of an asked write, 250,000 us, which the lab host's 4,000 us
/// stand under. The Region's refusal names the table and the Region, and the request's names the table,
/// the request and the floor of 250,000 us it stands at or under, so a file with a sound Region and a
/// short request reads its own cause. One file goes through the loader and the open both: the fixture's
/// own file loads and is refused by the open at its request of 4,000 us, and the same file with a store
/// call of 400 ms and a request of 300 ms, under a view period that admits such a call, loads and gives
/// the open its settings, so the loader's rule and the open's floor leave a file that is served. The loader holds a
/// file to the Region's form and to a request above zero; the open judges the values it is given again, and
/// builds no client over a refused one.
///
/// The settings the open builds from are held with no client made. For a request deadline of 400,000 us
/// they are the DynamoDB class under a deadline of 400 ms in `us-east-1`, whose endpoint is
/// `dynamodb.us-east-1.amazonaws.com`, with the table `kestrike-lab`, and for 250,001 us the class under
/// that deadline. Settings that took the store call's deadline for the request's state another deadline,
/// and fail the comparison. The open is held to those settings by the module's text: it calls the settings
/// once and builds its client and its table from that call's two values, and no case sends the table's
/// open a request.
#[test]
fn the_table_s_open_refuses_a_region_or_a_request_deadline_the_store_client_does_not_take() {
    let class = |deadline: std::time::Duration| {
        let service = kestrike_aws::Service {
            deadline,
            ..kestrike_aws::DYNAMODB
        };
        kestrike_aws::Config::new(service, "us-east-1").expect("the class in a Region")
    };
    let asking = |request: u64| Config {
        store_request_deadline_us: request,
        ..configured(INSTANCE)
    };
    let expected = class(std::time::Duration::from_millis(400));
    assert_eq!(expected.host(), "dynamodb.us-east-1.amazonaws.com");
    assert_eq!(
        crate::table::settings(&asking(400_000)),
        Ok((expected, "kestrike-lab"))
    );
    let least = class(std::time::Duration::from_micros(250_001));
    assert_eq!(
        crate::table::settings(&asking(250_001)),
        Ok((least, "kestrike-lab"))
    );
    // A second table in a second Region, each written out here: settings that gave the fixture's table or
    // Region for every file would state the name or the endpoint above.
    let elsewhere = Config {
        table: "kestrike-cell-2".to_owned(),
        region: "eu-west-1".to_owned(),
        ..asking(400_000)
    };
    let second =
        crate::table::settings(&elsewhere).map(|(aws, table)| (aws.host().to_owned(), table));
    let named = (
        "dynamodb.eu-west-1.amazonaws.com".to_owned(),
        "kestrike-cell-2",
    );
    assert_eq!(second, Ok(named));
    // One file through both: the fixture's file loads and the open refuses its request of 4,000 us, and
    // the same file with a view and a listing period of 2.5 s, a store call of 400 ms and a request of
    // 300 ms loads and gives the open its client's settings.
    let (files, state, fixture) = lab_host("table-served", None);
    let text = std::fs::read_to_string(&fixture).expect("the fixture's file");
    let served = served(&text);
    let path = files.join("served.conf");
    let mut file = std::fs::OpenOptions::new();
    let file = file.write(true).create_new(true).mode(0o600).open(&path);
    (file.expect("the served file"))
        .write_all(served.as_bytes())
        .expect("the served file's text");
    let settings = |path: &Path| {
        let loaded = Config::load(path).map_err(|refused| format!("{refused:?}"))?;
        crate::table::settings(&loaded).map(|(aws, table)| (aws, table.to_owned()))
    };
    let floor = "the table kestrike-lab: the store client takes no request of 4000 us, which stands at or \
                 under its floor of 250000 us";
    assert_eq!(settings(&fixture), Err(floor.to_owned()));
    let client = class(std::time::Duration::from_millis(300));
    assert_eq!(settings(&path), Ok((client, "kestrike-lab".to_owned())));
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
    let module = include_str!("table.rs");
    for built in [
        "let ((aws, table), region) = (settings(config)?, &config.region);",
        "let client = Client::new(aws, Https::new(), Role::instance(), SystemClock);",
        "let opened = Table::open(client, table);",
    ] {
        assert_eq!(module.matches(built).count(), 1, "{built}");
    }
    assert_eq!(module.matches("Client::new(").count(), 1, "one client");
    let unformed = Config {
        region: "US_EAST_1".to_owned(),
        ..asking(400_000)
    };
    let refused = |config: &Config| crate::table::opened(config).map(drop);
    let region = "the table kestrike-lab: the store client takes no Region US_EAST_1";
    assert_eq!(refused(&unformed), Err(region.to_owned()));
    for request in [0, 4_000, 250_000] {
        let line = format!(
            "the table kestrike-lab: the store client takes no request of {request} us, which stands \
             at or under its floor of 250000 us"
        );
        assert_eq!(refused(&asking(request)), Err(line));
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
/// bound on [`INSTANCE`]. `keys` replaces the key file's path where a row names another. The configuration
/// lists its own host, 7, as its one owner host: a seed is the lowest-numbered owner host's, so a file that
/// listed a host below 7 would have every seed word of a case refused, and a case that needs a second owner
/// host writes that host's line into its own copy of the file. The endpoint is 9, another number than the
/// host's, so a seed word that took the owner from the endpoint names another host than the cases expect.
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
        "format=1\nstate={}\nkeys={}\nendpoint=9\nport=4000\nclient.0=11@10.0.0.11:4100\n\
         client.1=12@10.0.0.12:4101\nput=11;12\nhugepages=/dev/hugepages\nno_iommu=0\n\
         registrant_max=8\nretry_max=3\nwindow_us=10000000\nreport_deadline_us=100000\n\
         report_period_us=90000\nclock_error_us=1000\npreempt_deadline_us=200000\nview_us=50000\n\
         listing_us=1000000\nstore_deadline_us=5000\nlisting_deadline_us=6000\n\
         volume_bytes=1073741824\nkeys_max=1024\nobject_bytes=253888\nattachment={INSTANCE}\n\
         table=kestrike-lab\nregion=us-east-1\nhost=7\nstore_request_deadline_us=4000\n\
         host.7={INSTANCE}\n",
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

/// The text `fixture` of [`lab_host`]'s file with four lines changed: a view and a listing period of 2.5 s,
/// a store call of 400 ms and a request of 300 ms, which the loader takes and the store client's settings
/// take.
pub(crate) fn served(fixture: &str) -> String {
    let lines = [
        ("view_us=50000\n", "view_us=2500000\n"),
        ("listing_us=1000000\n", "listing_us=2500000\n"),
        ("store_deadline_us=5000\n", "store_deadline_us=400000\n"),
        (
            "store_request_deadline_us=4000\n",
            "store_request_deadline_us=300000\n",
        ),
    ];
    lines.iter().fold(fixture.to_owned(), |text, (from, to)| {
        assert_eq!(text.matches(from).count(), 1, "{from:?}");
        text.replace(from, to)
    })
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
    invoked_by(words, host, identity, metadata, &opened)
}

/// As [`invoked`], with `store` in the place of the cases' open of the table's double.
fn invoked_over(
    words: &[&str],
    instance: &str,
    store: &dyn Fn(&Config) -> Result<Dynamo<Tabled>, String>,
) -> (Option<u8>, String, String) {
    let identity = Some((instance, BOOT));
    let (host, trees) = identity_host(identity);
    let ended = invoked_by(words, &host, identity, &Reader(Some(ZONE)), store);
    std::fs::remove_dir_all(trees).expect("the trees' removal");
    ended
}

/// As [`invoked_with`], with `store` as the word's open of its store.
fn invoked_by(
    words: &[&str],
    host: &Host,
    identity: Option<(&str, &str)>,
    metadata: &dyn Metadata,
    store: &dyn Fn(&Config) -> Result<Dynamo<Tabled>, String>,
) -> (Option<u8>, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut lab = Lab {
        host,
        built: &simulated,
        identity: &|| identity.map(|(instance, boot)| (instance.to_owned(), boot.to_owned())),
        metadata,
        store,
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
/// table lasts longer, and so is a text that is no number. The bound is the one the file states: under a file
/// whose store deadline is 4,500 us the key loads at 4,500 and is refused at 4,501 and at the fixture's 5,000,
/// which a loader that held the key to a constant would take.
#[test]
fn a_lab_build_loads_the_key_store_call_us_up_to_the_file_s_store_deadline() {
    let (files, state, config) = lab_host("store-paced", None);
    let fixture = std::fs::read_to_string(&config).expect("the configuration's text");
    let shorter = fixture.replace("store_deadline_us=5000\n", "store_deadline_us=4500\n");
    assert_ne!(shorter, fixture, "the fixture's store deadline");
    let load = |text: &str, line: &str| {
        let path = config.with_file_name("paced.conf");
        crate::run::tests::private(&path, &format!("{text}{line}"));
        let loaded = Config::load(&path).map(|config| config.store_call_us);
        std::fs::remove_file(path).expect("the file's removal");
        loaded.map_err(|refused| format!("{refused:?}"))
    };
    let loaded = |line: &str| load(&fixture, line);
    assert_eq!(load(&shorter, "store_call_us=4500\n"), Ok(4_500));
    for value in ["4501", "5000"] {
        let line = format!("store_call_us={value}\n");
        let refused = load(&shorter, &line).expect_err(value);
        assert!(
            refused.contains("Value") && refused.contains("store_call_us"),
            "a store deadline of 4,500 us: {refused}"
        );
    }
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

/// The read of the assignment under no lock gives, beside a held owner lock, the assignment `init` signed:
/// its instance is the host's, its volume the one of the host's mappings, and its zone the one the host's
/// metadata reports, and it is the value the lock's own read verifies. A read that took the owner lock is
/// refused here, since the lock is held.
#[test]
fn the_unlocked_read_gives_the_assignment_init_signed_beside_a_held_owner_lock() {
    let _locks = locking();
    let (files, state, config) = lab_host("unlocked", None);
    let words = ["init", "--config", config.to_str().expect("a path of text")];
    assert_eq!(invoked(&words, Some(INSTANCE)).0, Some(DONE));
    let lock = OwnerLock::acquire(&state).expect("the owner lock");
    let read = lab_unlocked_assignment(&state).expect("the read beside the held lock");
    let fields = read.fields();
    assert_eq!(
        (&*fields.instance, &*fields.volume, &*fields.az),
        (INSTANCE, "vol-0123456789abcdef0", ZONE)
    );
    assert_eq!(Ok(read), lock.verified_assignment());
    drop(lock);
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// The read under no lock refuses a host key and an assignment that the file's group may read, each with the
/// error of the lock's own read: `HostKey` for the key and `Assignment(Length)` for an assignment that is no
/// private file of the directory's owner. A read that took the two files by their paths, with no look at
/// their modes, returns the assignment in both rows.
#[test]
fn the_unlocked_read_refuses_a_file_of_a_wider_mode_with_the_lock_s_error() {
    let _locks = locking();
    let rows = [
        ("host.key", AdmissionError::HostKey),
        (
            "assignment",
            AdmissionError::Assignment(AssignmentError::Length),
        ),
    ];
    for (name, refusal) in rows {
        let (files, state, config) = lab_host(&format!("wider-{name}"), None);
        let words = ["init", "--config", config.to_str().expect("a path of text")];
        assert_eq!(invoked(&words, Some(INSTANCE)).0, Some(DONE), "{name}");
        let wider = std::fs::Permissions::from_mode(0o640);
        std::fs::set_permissions(state.join(name), wider).expect("the wider mode");
        let lock = OwnerLock::acquire(&state).expect("the owner lock");
        assert_eq!(lock.verified_assignment(), Err(refusal), "{name}");
        assert_eq!(lab_unlocked_assignment(&state), Err(refusal), "{name}");
        drop(lock);
        for dir in [files, state] {
            std::fs::remove_dir_all(dir).expect("the directory's removal");
        }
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
    // A first reset makes the file store's directory where none stands, and empties it.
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
/// word is none of the lab module's four, `init`, `reset`, `retire` and `abandon`, `run` among them,
/// prints nothing here and is left to the binary's entry, which
/// answers `run`, `supervise`, `status`, `launch` and `page` through their own modules, `format-set` through the lab
/// module's `format_set` and the exercise's four words through the module `exercise`, and refuses every other.
#[test]
fn a_bad_configuration_or_command_line_exits_2_ahead_of_the_owner_lock() {
    let _locks = locking();
    let staged: &dyn Fn(&Path) -> PathBuf = &|state| state.join("host.key.tmp");
    let entry: &dyn Fn(&Path) -> PathBuf = &|state| state.join("assignment");
    // A key file under the name of one of the supervisor's record files, which the owner's list of its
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
            "kestrike-owner: usage: kestrike-owner init --config FILE\n       kestrike-owner reset --config FILE\n       \
             kestrike-owner reset --config FILE fresh\n"
                .to_owned(),
        );
        // The one word a `reset` takes behind its file is `fresh`, and `init` takes none.
        let lines: [&[&str]; 5] = [
            &[command],
            &[command, "--config"],
            &[command, "--state", config],
            &[command, "--config", config, "stale"],
            &[command, "--config", config, "fresh", "fresh"],
        ];
        for line in lines {
            assert_eq!(invoked(line, Some(INSTANCE)), usage, "{line:?}");
        }
        let seeds = ["init", "--config", config, "fresh"];
        assert_eq!(invoked(&seeds, Some(INSTANCE)), usage, "{seeds:?}");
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
/// lock free it removes the store session's watermark log and the volume's local record, keeps the key file,
/// the host key, the assignment and the mappings byte for byte, and seeds no record: it sends the table no
/// request, so the records a seed left there stand, which are the cell's to empty, and the file store's
/// directory stands empty. Last it writes the watermark log's first record, which is loaded and held to the
/// empty watermark under one link ([`looked`]) and is not the log the seed's session left, so the session
/// of a host that seeds nothing opens behind its reset, with the table sent nothing; a first record that
/// held a mark, or a log that does not read, fails the case. The
/// assignment still verifies behind it, and a second `reset` removes that log alone and writes it again. The door's reset under another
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
    let (first, log) = (first_log(&state), state.join("watermark"));
    let mut lock = OwnerLock::acquire(&state).expect("the owner lock");
    let (nvme, table) = (mapping(DeviceKind::Ebs, 0x8061), tabled(&state));
    let seed = (seed_layout(), 1024);
    let seeded = lab_seed(&mut lock, &nvme, Dynamo(table.clone()), own_host(), seed);
    assert_eq!(seeded, Ok(SEEDED.to_owned()));
    let records = (table.keys(), table.calls());
    assert_eq!(records.0.len(), 3, "{records:?}");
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
    let marked = read_own(&log).expect("the log behind the seed's session");
    assert_ne!(marked, first, "the seed's session raised the log's marks");
    assert_eq!(
        invoked(&["reset", "--config", config], Some(INSTANCE)),
        (
            Some(DONE),
            "reset: 2 entries removed\n".to_owned(),
            String::new()
        )
    );
    assert_eq!(stored(), 0, "the file store's directory stands empty");
    assert!(!state.join("authority").exists());
    let recorded = "the reset's log holds the empty watermark";
    assert_eq!(looked(&log), Ok((Watermark::default(), 1)), "{recorded}");
    assert_eq!(
        (table.keys(), table.calls()),
        records,
        "a reset sends the table nothing"
    );
    assert_eq!(bytes(), kept);
    let mut lock = OwnerLock::acquire(&state).expect("the owner lock");
    lock.verified_assignment().expect("the assignment verifies");
    let opened = lab_store(&mut lock, &nvme, Dynamo(table.clone()), 0).map(drop);
    let unseeded = "a session opens behind the reset of a host that seeds nothing";
    assert_eq!(opened, Ok(()), "{unseeded}");
    assert_eq!(
        (table.keys(), table.calls()),
        records,
        "the open sends the table nothing"
    );
    drop(lock);
    assert_eq!(
        invoked(&["reset", "--config", config], Some(INSTANCE)),
        (
            Some(DONE),
            "reset: 1 entries removed\n".to_owned(),
            String::new()
        )
    );
    assert_eq!(looked(&log), Ok((Watermark::default(), 1)), "{recorded}");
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

/// `reset --config FILE fresh` seeds a fresh volume's records in the configuration's table, here the double
/// over the table of the case's state directory, behind its reset, and no other word seeds. `init` and
/// `reset` open no table and create no record of it, and the reset leaves the watermark log's first
/// record. Under a held lock the seed word fails with nothing
/// changed and the table sent no request for an item, and over a table whose open is refused it fails ahead of the lock
/// with the local record in its place. On a host whose instance or boot does not read, on one whose mappings
/// another instance wrote, and over a configuration whose `attachment` and own `host.<n>` lines agree on
/// another instance than the host's, as a copy of another host's file does, it ends ahead of the table's
/// open with nothing removed. A configuration whose keys have no coverage pages that the shard
/// record's create admits ends it with status 2 ahead of the lock, with nothing removed. Under the lock, ahead of its reset's first removal, it asks the
/// seed's mapping refusals: over a mapping that is recorded anew while the table opens, and over one of a
/// single reach, it fails with the refusal's line, and the local record, the log and both directories stand
/// byte for byte. With both out of the way it removes the local record and the log
/// the reset left, prints the
/// entries removed and the seed's line ([`SEEDED`]: host 7 of the configuration's `host` line, so a seed
/// that named every owner host 1 fails), and leaves the watermark log and three records: the shard's, which
/// names host 7 the owner of the mapped volume at generation 1 and attempt 0, its one coverage page, and the
/// volume's, whose layout is the one a start plans from the configuration for the mapped device, so the
/// layout read answers it and a session opens. A second seed word over the standing records, behind a
/// bump of the shard's record, removes the log, records a new one, states the shard's record at version 2
/// and writes the table nothing. Over a table whose shard record
/// names another owner, as a second host's seed finds it, the word fails behind its reset with the seed's
/// refusal: the local record is gone, a watermark log stands, and the table's records are the other
/// host's. The configuration lists a second owner host under a number above its own, host 9: a seed is
/// the lowest-numbered owner host's, and a word that refused beside any other owner host refuses here.
#[test]
fn reset_fresh_seeds_the_configured_host_s_records_behind_its_reset_and_no_other_word_seeds() {
    let _locks = locking();
    let (files, state, path) = lab_host("seed", None);
    let text = std::fs::read_to_string(&path).expect("the configuration");
    let own = format!("host.7={INSTANCE}\n");
    let paired = text.replacen(&own, &format!("{own}host.9=i-0aaaaaaaaaaaaaaa0\n"), 1);
    assert_ne!(paired, text, "the configuration holds its own owner line");
    std::fs::write(&path, paired).expect("the configuration with a higher owner host");
    let config = path.to_str().expect("a path of text");
    let (table, log, local) = (
        tabled(&state),
        state.join("watermark"),
        state.join("authority"),
    );
    let fresh = || invoked(&["reset", "--config", config, "fresh"], Some(INSTANCE));
    let failed = |line: &str| {
        (
            Some(FAILED),
            String::new(),
            format!("kestrike-owner: reset: {line}\n"),
        )
    };
    for word in ["init", "reset"] {
        let (status, ..) = invoked(&[word, "--config", config], Some(INSTANCE));
        assert_eq!(status, Some(DONE), "{word}");
    }
    let unopened = (
        table.opens(),
        table.calls(),
        table.keys().len(),
        log.exists(),
    );
    assert_eq!(
        unopened,
        (0, (0, 0), 0, true),
        "init and reset open no table and seed no record, and the reset leaves a log"
    );
    std::fs::write(&local, b"a local record").expect("the local record");
    let held = OwnerLock::acquire(&state).expect("the owner lock");
    let before = snapshot([&files, &state]);
    let locked = failed("refused: the state directory's lock is held");
    assert_eq!((fresh(), table.calls()), (locked, (0, 0)));
    assert_eq!(snapshot([&files, &state]), before);
    // The table's open stands ahead of the lock: over a shut table the open's refusal is the word's, under
    // the held lock as well. A seed word that took the lock ahead of its preparation would name the lock.
    table.set_away(false, true);
    assert_eq!(fresh(), failed(SHUT), "under the held lock");
    drop(held);
    assert_eq!(fresh(), failed(SHUT));
    assert_eq!(
        snapshot([&files, &state]),
        before,
        "a refused open removes nothing"
    );
    table.set_away(false, false);
    // The host's identity, ahead of the table's open. A seed word that held the configuration's instance
    // to no read of the host would seed the other host's first attach here and print the seed's line.
    let stood = (snapshot([&files, &state]), table.opens(), table.calls());
    let words = ["reset", "--config", config, "fresh"];
    let unread = failed("the host's instance or its boot cannot be read");
    assert_eq!(invoked(&words, None), unread);
    const OTHER: &str = "i-0fedcba9876543210";
    let unheld = failed("the mappings are not this host's from this boot: Instance");
    assert_eq!(invoked(&words, Some(OTHER)), unheld);
    // The same instance in a later boot, as the host reads behind a reboot: the mappings are an earlier
    // boot's. A seed word that held the mappings to the instance alone would go on to the table's open.
    let later = "6f2a9a1c-0000-4000-8000-000000000002";
    let rebooted = failed("the mappings are not this host's from this boot: Boot");
    assert_eq!(invoked_in(&words, Some((INSTANCE, later))), rebooted);
    let text = std::fs::read_to_string(&path).expect("the configuration");
    let copied = text.replace(INSTANCE, OTHER);
    assert_eq!(
        copied.matches(OTHER).count(),
        2,
        "the two lines of the instance"
    );
    std::fs::write(&path, copied).expect("the configuration");
    let another = format!(
        "kestrike-owner: reset: the configuration's own host is the instance {OTHER}, and this host \
         reads as {INSTANCE}\n"
    );
    assert_eq!(fresh(), (Some(REFUSED), String::new(), another));
    std::fs::write(&path, text).expect("the configuration");
    let kept = "an identity the seed refuses: nothing is removed and the table is not opened";
    let stands = (snapshot([&files, &state]), table.opens(), table.calls());
    assert_eq!(stands, stood, "{kept}");
    // Three ends of the word, each with nothing of the table written. A plan the configuration's values
    // refuse ends it with status 2 and mappings that record no volume with status 1, both ahead of the
    // table's open and with nothing removed. A reset that ends short, here over a directory at the
    // supervisor's record's name, ends it with the reset's line and seeds nothing: a seed word that seeded
    // behind every reset would leave the table's three records behind the same line.
    let stood = (snapshot([&files, &state]), table.opens(), table.calls());
    let text = std::fs::read_to_string(&path).expect("the configuration");
    let large = text.replace("object_bytes=253888\n", "object_bytes=300000\n");
    assert_ne!(large, text, "the fixture's largest object");
    std::fs::write(&path, large).expect("the configuration");
    let (status, out, err) = fresh();
    let unplanned = "kestrike-owner: reset: the configuration is refused for the mapped ebs device \
                     0000:00:1f.0: the values of object_bytes are refused: ";
    assert_eq!((status, out.as_str()), (Some(REFUSED), ""), "{err}");
    assert!(err.starts_with(unplanned), "{err}");
    std::fs::write(&path, text).expect("the configuration");
    let ends = (snapshot([&files, &state]), table.opens(), table.calls());
    assert_eq!(ends, stood, "a refused plan");
    record(&state, None);
    let unmapped = (snapshot([&files, &state]), table.opens(), table.calls());
    assert_eq!(fresh(), failed("the mappings record no volume"));
    let ends = (snapshot([&files, &state]), table.opens(), table.calls());
    assert_eq!(ends, unmapped, "mappings with no volume");
    record(&state, Some(&mapping(DeviceKind::Ebs, 0x8061)));
    let taken = state.join("supervisor");
    std::fs::create_dir(&taken).expect("a directory at the record's name");
    let (status, out, err) = fresh();
    let short = "kestrike-owner: reset: supervisor's records: the entry \"supervisor\" of the state directory \
                 is no regular file";
    assert_eq!((status, out.as_str()), (Some(FAILED), ""), "{err}");
    assert!(err.starts_with(short), "{err}");
    assert_eq!(
        (table.keys().len(), table.calls()),
        (0, (0, 0)),
        "a reset that ended short seeds nothing"
    );
    std::fs::remove_dir(&taken).expect("the case's directory");
    // Keys with no pages that the shard record's create admits: the 4,000,000 entries of 1,000,000 keys
    // stand above the create's ceiling of 3,670,015. A seed word that sized its pages behind its reset
    // would print the entries it removed and the seed's refusal behind them, with status 1.
    let text = std::fs::read_to_string(&path).expect("the configuration");
    let wide = text.replace("keys_max=1024\n", "keys_max=1000000\n");
    assert_ne!(wide, text, "the fixture states 1,024 keys");
    std::fs::write(&path, wide).expect("the configuration");
    let stood = (snapshot([&files, &state]), table.calls());
    let unpaged = "kestrike-owner: reset: owner store: the store's limits on a coverage page and the \
                   bounds of a shard record's create hold no pages for 1000000 keys\n";
    assert_eq!(fresh(), (Some(REFUSED), String::new(), unpaged.to_owned()));
    let kept =
        "keys with no pages: nothing is removed and the table is sent no request for an item";
    assert_eq!((snapshot([&files, &state]), table.calls()), stood, "{kept}");
    // The sizing stands ahead of the lock: under a held lock the word ends on the sizing's line again,
    // behind one open of the table. A seed word that sized its pages under the lock would end on the held
    // lock's line with status 1.
    let held = OwnerLock::acquire(&state).expect("the owner lock");
    let opens = table.opens();
    let ended = (fresh(), table.opens() - opens, table.calls());
    let sized = (Some(REFUSED), String::new(), unpaged.to_owned());
    assert_eq!(ended, (sized, 1, stood.1), "under the held lock");
    drop(held);
    std::fs::write(&path, text).expect("the configuration");
    // A mapping the seed refuses: bound again while the table opens, here inside the injected open, and
    // then of a single reach. A seed word that ran its reset ahead of the check would print the entries
    // it removed and leave neither the local record nor the log.
    let shared = mapping(DeviceKind::Ebs, 0x8061);
    let moved = NvmeBinding {
        bdf: "0000:00:1e.0".into(),
        ..shared.clone()
    };
    let stood = std::cell::RefCell::new(None);
    let rebound = |config: &Config| {
        record(&config.state, Some(&moved));
        *stood.borrow_mut() = Some(snapshot([&files, &state]));
        opened(config)
    };
    let words = ["reset", "--config", config, "fresh"];
    let another = "owner store: the mappings of the locked state directory record another binding";
    assert_eq!(invoked_over(&words, INSTANCE, &rebound), failed(another));
    let bound = "a mapping bound again while the table opened: nothing is removed";
    assert_eq!(Some(snapshot([&files, &state])), stood.take(), "{bound}");
    // Mappings that another boot's binder, and then another instance's, wrote while the table opened,
    // each with the entry the plan read. A seed word that compared the entry alone under the lock would
    // run its reset over them and print the entries it removed.
    for (instance, boot, other) in [(INSTANCE, later, "Boot"), (OTHER, BOOT, "Instance")] {
        record(&state, Some(&shared));
        let replaced = |config: &Config| {
            let read = Mappings::ruled_at(&config.state).expect("the mappings");
            let (instance, boot) = (instance.into(), boot.into());
            let other = Mappings {
                instance,
                boot,
                ..read
            };
            let written = other.write(&kestrike::bind::mappings_path(&config.state));
            written.expect("the replaced mappings");
            *stood.borrow_mut() = Some(snapshot([&files, &state]));
            opened(config)
        };
        let unheld = format!("the mappings are not this host's from this boot: {other}");
        let ended = invoked_over(&words, INSTANCE, &replaced);
        assert_eq!(ended, failed(&unheld), "{other}");
        let kept = "mappings replaced while the table opened: nothing is removed";
        assert_eq!(Some(snapshot([&files, &state])), stood.take(), "{kept}");
    }
    record(&state, Some(&mapping(DeviceKind::Nvme, 0xcd01)));
    let before = snapshot([&files, &state]);
    assert_eq!(fresh(), failed(&single("nvme", Reach::Instance)));
    let reach = "a mapping of a single reach: nothing is removed";
    assert_eq!(snapshot([&files, &state]), before, "{reach}");
    // Several owners over that drive, whose kind takes them: the seed's plan is one owner's over the whole
    // device, so the word ends at its plan, ahead of the table's open and of the lock. A seed word whose
    // plan took the count of owners would open the table and end on the mapping's reach.
    let (text, opens) = (std::fs::read_to_string(&path), table.opens());
    let text = text.expect("the configuration");
    let two = text.replace("port=4000\n", "port=4000\nowners=2\n");
    std::fs::write(&path, two).expect("the configuration");
    let several = "kestrike-owner: reset: the configuration is refused for the mapped nvme device \
                   0000:00:1f.0: the values of owners are refused: 2 owners share the device, each over \
                   a range of its own, and this plan is one owner's over the whole device\n";
    let ended = (fresh(), table.opens() - opens);
    std::fs::write(&path, text).expect("the configuration");
    let planned = (Some(REFUSED), String::new(), several.to_owned());
    assert_eq!(ended, (planned, 0), "several owners");
    assert_eq!(snapshot([&files, &state]), before, "several owners");
    assert_eq!(
        table.calls(),
        (0, 0),
        "neither refusal sends the table a request for an item"
    );
    record(&state, Some(&shared));
    let seeded = |removed: u8| {
        let line = format!("reset: {removed} entries removed; {SEEDED}\n");
        (Some(DONE), line, String::new())
    };
    // A regular file in the file store's directory, as an earlier build or a soak leaves one: the word's
    // reset removes it and counts it with the local record and the log.
    let left = state.join(kestrike::soak::STORE_DIR);
    let mut made = std::fs::DirBuilder::new();
    let made = made.recursive(true).mode(0o700).create(&left);
    made.expect("the store directory");
    std::fs::write(left.join("shard-1"), b"a record").expect("a record of the file store");
    let counted = "the local record, the reset's log and the store directory's entry";
    assert_eq!(fresh(), seeded(3), "{counted}");
    assert!(
        !local.exists() && own_file(&log) && !left.join("shard-1").exists(),
        "the reset's removals and its log"
    );
    let keys = ["page#1#0", "shard#1", "volume#vol-0123456789abcdef0"];
    assert_eq!(table.keys(), keys);
    let nvme = mapping(DeviceKind::Ebs, 0x8061);
    let mut store = Dynamo(table.clone());
    let named = |store: &mut Dynamo<Tabled>| {
        let held = store.read(&Key::Shard(shard(1))).expect("a read");
        let held = held.expect("the shard's record");
        let record = ShardRecord::decode(&held.value).expect("a shard record");
        let owner = (record.owner.get(), record.generation.get(), record.attempts);
        (held.version.get(), owner, record.active.as_str().to_owned())
    };
    assert_eq!(named(&mut store), (1, (7, 1, 0), SERVED.to_owned()));
    let loaded = Config::load(&path).expect("the lab configuration loads");
    let cpus = CpuSet::current().expect("the thread's affinity mask");
    let planned = Plan::starting(&loaded, cpus, Some(&nvme)).expect("the configuration's plan");
    assert_eq!(lab_layout(&mut store, &nvme), Ok(Some(planned.layout())));
    // The layout by hand from the fixture's `keys_max=1024` and its object of one extent: 1,024 keys, 64
    // spare objects and 68 removal slots above them are 1,156 entries; four slots of 30 units behind the
    // nine first units are 129 units, four delta blocks a key are 4,096, and the root's unit of four rounds
    // their 4,225 up to 4,228. A seed that wrote the cases' small layout would state 64 units.
    let by_hand = Layout {
        units: 4228,
        slots: 4,
        slot_units: 30,
        entries: 1156,
    };
    assert_eq!(planned.layout(), by_hand, "the seeded layout, by hand");
    let mut lock = OwnerLock::acquire(&state).expect("the owner lock");
    let opened = lab_store(&mut lock, &nvme, Dynamo(table.clone()), 0).map(drop);
    assert_eq!(opened, Ok(()), "a session opens behind the seed");
    drop(lock);
    // A session's bump stands between the two seed words: the second word's line states version 2, and it
    // writes the table nothing. A seed word that printed a constant version would state version 1.
    assert_eq!(bumped(&table), 2);
    let writes = table.calls().1;
    let second = format!(
        "reset: 1 entries removed; {}{FOUND}\n",
        SEEDED.replace("at version 1", "at version 2")
    );
    assert_eq!(
        fresh(),
        (Some(DONE), second, String::new()),
        "a second seed over the standing records"
    );
    assert_eq!(
        (table.keys(), named(&mut store).0, table.calls().1),
        (keys.map(str::to_owned).to_vec(), 2, writes)
    );
    // Another host's record of the shard, as a second host's seed finds it: host 8 in host 7's place.
    let held = store.read(&Key::Shard(shard(1))).expect("a read");
    let held = held.expect("the shard's record");
    let mut other = ShardRecord::decode(&held.value).expect("a shard record");
    other.owner = OwnerHost::new(8).expect("a host number");
    let moved = StoreWrite::Exact {
        expect: held.version,
        value: other.encode(),
    };
    let written = store.write(&Key::Shard(shard(1)), &moved);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    std::fs::write(&local, b"a local record").expect("the local record");
    // The whole record as it stands ahead of the word, and the table's count of writes: the turned-down
    // seed changes neither, and its line names the kind of the turn-down. A seed word that wrote the
    // shard's record over another host's, or that put any field of it back, would change one of them.
    let stood = store.read(&Key::Shard(shard(1))).expect("a read");
    let stood = stood.map(|item| (item.version, item.value));
    let sent = table.calls().1;
    let (status, out, err) = fresh();
    assert_eq!((status, out.as_str()), (Some(FAILED), ""), "{err}");
    let conflict = "kestrike-owner: reset: 2 entries removed; the seed is refused: owner store: the seed of \
                    shard 1 and of volume vol-0123456789abcdef0: Conflict; a record of the volume may stand \
                    in the table\n";
    assert_eq!(err, conflict);
    assert!(
        !local.exists() && own_file(&log),
        "what the refused seed leaves"
    );
    let after = store.read(&Key::Shard(shard(1))).expect("a read");
    let after = after.map(|item| (item.version, item.value));
    assert_eq!(
        (after, table.calls().1),
        (stood, sent),
        "the record and the writes"
    );
    assert_eq!(named(&mut store).1.0, 8, "the other host's record stands");
    // A table that opens and then does not answer: the word's reset has run, the seed's first read fails,
    // and the word ends with status 1 and the seed's line, with no write sent.
    table.set_away(true, false);
    let asked = table.calls();
    let (status, out, err) = fresh();
    table.set_away(false, false);
    assert_eq!((status, out.as_str()), (Some(FAILED), ""), "{err}");
    let unanswered = "kestrike-owner: reset: 1 entries removed; the seed is refused: owner store: the seed \
                      of shard 1 and of volume vol-0123456789abcdef0: Store(Unavailable); a record of the \
                      volume may stand in the table\n";
    assert_eq!(err, unanswered);
    assert_eq!(
        table.calls(),
        (asked.0 + 1, asked.1),
        "one read and no write"
    );
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// `reset --config FILE fresh` on a host that is not the configuration's lowest-numbered owner host is
/// refused by name at status 2, ahead of the table's open and of the owner lock, with no entry removed and
/// no record written: the host is number 7, and the configuration lists host 3 as an owner beside it. A
/// seed word that went on would name host 7 the shard's owner under the first attach entry's key, which is
/// not the key its assignment gives it. Under a held lock the line is still the seed's, and `reset` with
/// no word behind its file runs on that host as on every other.
#[test]
fn reset_fresh_on_a_host_with_an_owner_host_numbered_below_it_is_refused_by_name() {
    let _locks = locking();
    let (files, state, path) = lab_host("later-seed", None);
    let text = std::fs::read_to_string(&path).expect("the configuration");
    let own = format!("host.7={INSTANCE}\n");
    let listed = text.replacen(&own, &format!("host.3=i-0aaaaaaaaaaaaaaa0\n{own}"), 1);
    assert_ne!(listed, text, "the configuration holds its own owner line");
    std::fs::write(&path, listed).expect("the configuration with a second owner host");
    let config = path.to_str().expect("a path of text");
    let table = tabled(&state);
    let (status, ..) = invoked(&["init", "--config", config], Some(INSTANCE));
    assert_eq!(status, Some(DONE), "init");
    std::fs::write(state.join("authority"), b"a local record").expect("the local record");
    let before = snapshot([&files, &state]);
    let later = "kestrike-owner: reset: the configuration is refused for a fresh seed: it lists 1 of its \
                 owner hosts under a number below its own host 7, and a seed is the lowest-numbered owner \
                 host's\n";
    let refused = (Some(REFUSED), String::new(), later.to_owned());
    let fresh = || invoked(&["reset", "--config", config, "fresh"], Some(INSTANCE));
    assert_eq!(fresh(), refused);
    let held = OwnerLock::acquire(&state).expect("the owner lock");
    assert_eq!(fresh(), refused, "ahead of the owner lock");
    drop(held);
    assert_eq!((table.opens(), table.calls()), (0, (0, 0)));
    assert_eq!(snapshot([&files, &state]), before, "nothing is removed");
    let (status, out, _) = invoked(&["reset", "--config", config], Some(INSTANCE));
    assert_eq!(
        (status, out.as_str()),
        (Some(DONE), "reset: 1 entries removed\n")
    );
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// `reset --config FILE fresh` over an assignment that stands under another incarnation than 1 is refused
/// by name at status 1, under the owner lock and ahead of the reset's first removal. `init` ran while the
/// configuration listed host 3 as an owner below host 7, so the assignment signs incarnation 2; that
/// line is then taken out, and the list ranks host 7 the lowest. Nothing is removed and the table, which
/// the word opened ahead of the lock, is sent no request. A seed word that held the list alone would
/// remove the local record and seed a first attach entry whose key no start of this host accepts. An
/// assignment that stands and does not verify, here the signed one with its last byte changed, is
/// refused the same way by its own line, with the table opened a second time and sent no request: a
/// seed word that read every failed read of the assignment as
/// an absent name would remove the local record and seed under an assignment that a start refuses. A
/// plain `reset` runs over that assignment as over any other.
#[test]
fn reset_fresh_over_an_assignment_of_another_incarnation_is_refused_by_name_with_nothing_removed() {
    let _locks = locking();
    let (files, state, path) = lab_host("stale-rank", None);
    let text = std::fs::read_to_string(&path).expect("the configuration");
    let own = format!("host.7={INSTANCE}\n");
    let listed = text.replacen(&own, &format!("host.3=i-0aaaaaaaaaaaaaaa0\n{own}"), 1);
    assert_ne!(listed, text, "the configuration holds its own owner line");
    std::fs::write(&path, listed).expect("the configuration with a second owner host");
    let config = path.to_str().expect("a path of text");
    let table = tabled(&state);
    let (status, ..) = invoked(&["init", "--config", config], Some(INSTANCE));
    assert_eq!(status, Some(DONE), "init");
    let signed = lab_unlocked_assignment(&state).expect("the assignment init signed");
    assert_eq!(signed.fields().incarnation.get(), 2);
    std::fs::write(&path, text).expect("the configuration with host 7 alone");
    record(&state, Some(&mapping(DeviceKind::Ebs, 0x8061)));
    std::fs::write(state.join("authority"), b"a local record").expect("the local record");
    let before = snapshot([&files, &state]);
    let other = "kestrike-owner: reset: the assignment that stands signs another incarnation than the \
                 first attach entry's, which a seed binds\n";
    let fresh = invoked(&["reset", "--config", config, "fresh"], Some(INSTANCE));
    assert_eq!(fresh, (Some(FAILED), String::new(), other.to_owned()));
    assert_eq!(
        (table.opens(), table.calls(), table.keys().len()),
        (1, (0, 0), 0),
        "the table is opened and sent no request"
    );
    assert_eq!(snapshot([&files, &state]), before, "nothing is removed");
    let assignment = state.join("assignment");
    let mut torn = std::fs::read(&assignment).expect("the assignment's bytes");
    *torn.last_mut().expect("an assignment of some bytes") ^= 1;
    std::fs::write(&assignment, &torn).expect("an assignment that does not verify");
    let before = snapshot([&files, &state]);
    let unverified = "kestrike-owner: reset: the assignment that stands does not verify, and a start \
                      behind a seed refuses it\n";
    let fresh = invoked(&["reset", "--config", config, "fresh"], Some(INSTANCE));
    assert_eq!(fresh, (Some(FAILED), String::new(), unverified.to_owned()));
    assert_eq!(
        (table.opens(), table.calls(), table.keys().len()),
        (2, (0, 0), 0),
        "the table is opened a second time and sent no request"
    );
    assert_eq!(snapshot([&files, &state]), before, "nothing is removed");
    let (status, out, _) = invoked(&["reset", "--config", config], Some(INSTANCE));
    assert_eq!(
        (status, out.as_str()),
        (Some(DONE), "reset: 1 entries removed\n")
    );
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// The premise of a lab takeover, what it is no evidence for, and the two
/// limits of a lab pair's standby, written out.
const PREMISE: &str = "both owner hosts held the volume's attachment from the start; the loss was a loss \
    of the owner's processes, not of an instance; the listing was configured; a lab command nominated; \
    each owner's clock was the one its configuration named, the fixture where it names none. It is \
    evidence for none of: a loss the control plane reports, a detector's \
    nomination, a trusted clock, expiry across a takeover. Two limits of the lab pair stand beside it. \
    The standby's attach record was written with no listing, for an attach that follows its record, while \
    this host's instance held the attachment from the start, so the record stands for an absence that did \
    not hold. And the standby that waits holds no disk handle: its controller stands at its proven stop, \
    attached under its device lock, with no reservation command and no read or write sent, and through \
    the wait it holds its port and, with no IOMMU, the mark of the boot. So a takeover's write commits in \
    its wait and the device half runs in its next start, in that start's lineage arm, whose open line, \
    opened warm or opened cold, stands at a tenure above the former owner's. Between that write and that \
    start's preempt the former owner's registration holds the device's reservation, and the supervisor's \
    backoff and one start lie in that time";

/// The limit of a lab nomination's fence, written out.
const LIMIT: &str = "the fence's mark is a lab command's; no detach was asked of a control plane; the \
    former owner's instance kept its attachment; the listings behind the mark were stated and not read; \
    what stood between the former owner and the volume was its end and the device's reservation, which \
    was the former owner's own until the next start's preempt; no run under it is evidence for the fence, \
    for a control plane's detach, or for FENCE-EXCLUSION or FENCE-RETENTION of \
    docs/storage-assumptions.md";

/// What starts a lab takeover and what a nomination did, written out.
const STARTED: &str = "in the standby's wait the mark that this command writes starts the takeover, or \
    a mark that it finds standing behind a nomination that stopped, whose cycle does not count; a \
    witness with no mark starts a takeover that is refused with no write and no device command, so a \
    run cannot tell from its records which of the two that wait took first; what this nomination does \
    is the designation, the witness and the fence";

/// One `nominate` over `words`, with the table of the configuration's state directory as its store, a
/// record whose children do not run, and no wait: a word that waited fails its case.
fn nominate(words: &[&str]) -> (Option<u8>, String, String) {
    nominate_on(words, Some((INSTANCE, BOOT)))
}

/// As [`nominate`], on a host whose instance and boot read as `identity`.
fn nominate_on(words: &[&str], identity: Option<(&str, &str)>) -> (Option<u8>, String, String) {
    let words: Vec<OsString> = words.iter().map(OsString::from).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let status = Nominate {
        store: &opened,
        identity: &|| identity.map(|(instance, boot)| (instance.to_owned(), boot.to_owned())),
        built: &|| Ok(BuiltHere::no_device()),
        running: &|_| false,
        pause: &|_| panic!("a nomination that is refused waits for nothing"),
        out: &mut out,
        err: &mut err,
    }
    .invoked(&words);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("text");
    (status, text(out), text(err))
}

/// A command line of `nominate` in another form than `nominate --config FILE`, and a FILE the loader
/// refuses, each end at status 2 with the usage text or the refusal's line and nothing else: no table is
/// opened and no byte of either directory changes. A first word that is not `nominate` is not the word's.
/// The usage text holds, as this case writes them out: the form's line at its start, the premise, the
/// limit of the fence and what starts the takeover, the three status lines at its end, and three
/// sentences of its body: that a nomination that writes the mark takes 600 s at the least, that one
/// nominate runs at a time over a state directory, and what the operator does behind a write that
/// ended unknown. A usage that lost one of them fails here, where a comparison with the word's own
/// text would pass.
#[test]
fn nominate_refuses_another_command_line_and_a_refused_configuration_at_status_2_with_nothing_opened()
 {
    let _locks = locking();
    let (files, state, path) = lab_host("nominate-refused", None);
    let config = path.to_str().expect("a path of text");
    let table = tabled(&state);
    let before = snapshot([&files, &state]);
    let usage = format!("{}\n", crate::nominate::usage());
    let statuses = "\nstatuses:\n  0  the nomination ran, and the supervisor's record shows a child that \
                    serves\n  1  the word ended short behind a configuration it accepted\n  2  the \
                    command line or the configuration is refused: no table was opened and nothing was \
                    written\n";
    assert!(
        usage.starts_with("usage: kestrike-owner nominate --config FILE\n"),
        "{usage}"
    );
    for part in [PREMISE, LIMIT, STARTED] {
        assert!(usage.contains(part), "the usage lacks: {part}");
    }
    let sentences = [
        "A nomination that writes the mark so takes 600 s at the least, and no option, configuration \
         member or environment value shortens it.",
        "One nominate runs at a time over a state directory: a second beside a first writes the \
         watermark log the first works under, and either can then end on that log behind whatever it \
         had written.",
        "A mark that committed behind an unknown answer starts the takeover all the same, so behind \
         such a nominate the standby's supervisor can have started its next child by itself, and \
         nothing holds that start: the operator stops the standby's unit, discards the cycle and \
         resets the store ahead of the next cycle's first start of either owner.",
    ];
    for sentence in sentences {
        assert!(usage.contains(sentence), "the usage lacks: {sentence}");
    }
    assert!(usage.ends_with(statuses), "{usage}");
    let lines: [&[&str]; 4] = [
        &["nominate"],
        &["nominate", "--config"],
        &["nominate", "--file", config],
        &["nominate", "--config", config, "fresh"],
    ];
    for words in lines {
        let refused = (Some(REFUSED), String::new(), usage.clone());
        assert_eq!(nominate(words), refused, "{words:?}");
    }
    let absent = files.join("absent.conf");
    let absent = absent.to_str().expect("a path of text");
    let (status, out, err) = nominate(&["nominate", "--config", absent]);
    let opening = "kestrike-owner: nominate: the configuration is refused: ";
    assert_eq!((status, out.as_str()), (Some(REFUSED), ""));
    assert!(err.starts_with(opening), "{err}");
    assert_eq!(nominate(&["start", "--config", config]).0, None);
    assert_eq!((table.opens(), table.calls()), (0, (0, 0)));
    assert_eq!(snapshot([&files, &state]), before);
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// `nominate` reads the host's assignment beside a held owner lock and reads the shard's record through
/// the table it opened: on the host a seed named owner, the word ends at status 1 with the nomination's
/// refusal of an owner that is not the pair's other host, by name, behind one open of the table and no
/// write to it, and it prints no report. Of the two directories, that run changes one entry: it records the
/// nomination's own watermark log in the state directory, and writes no witness. On a host that `init`
/// has not run on, it ends at status 1 with the assignment's refusal and opens no table. A word that took
/// the owner lock ends on the held lock with another line, one that opened the table ahead of the
/// assignment opens it on the unprovisioned host, and one whose refusal left a witness, or another entry,
/// fails the look at the two directories.
///
/// ENROLLS-AS-SIGNED through the word, on a second host: a pair's second owner host, whose assignment
/// signs incarnation 2, over a table that holds the seed of the pair's first owner host, host 3, for this
/// host's volume, which no owner has served. The volume's record holds host 3's one attach entry, so
/// this host's entry would be its second, under incarnation 2: the nomination passes its check of the
/// incarnation and ends at its attach record, which the reconciler refuses `Conflict` over a volume
/// that no owner serves. The word ends at status 1 with the three lines of a run and that refusal's
/// line, and writes nothing to the table. A word that handed the nomination another incarnation than
/// its assignment signs ends with the incarnation's line instead. In that row the assignment's
/// incarnation and the host's rank in the configuration's list are both 2, so a word that handed
/// the rank passes it. A second row holds the two apart: `init` ran ahead of host 3's line, so the
/// assignment signs 1 where the list ranks the host second, and the word ends with the line of an
/// attach entry that enrolls under another incarnation than its assignment signs, with no write.
#[test]
fn nominate_reads_the_assignment_beside_a_held_lock_and_ends_with_the_nomination_s_refusal_by_name()
{
    let _locks = locking();
    let (files, state, path) = lab_host("nominate-held", None);
    let config = path.to_str().expect("a path of text");
    let table = tabled(&state);
    let words = ["nominate", "--config", config];
    let unsigned = "kestrike-owner: nominate: the assignment: HostKey\n";
    let failed = |line: &str| (Some(FAILED), String::new(), line.to_owned());
    assert_eq!(nominate(&words), failed(unsigned));
    assert_eq!(
        table.opens(),
        0,
        "no table is opened ahead of the assignment"
    );
    for word in [
        &["init", "--config", config][..],
        &["reset", "--config", config, "fresh"],
    ] {
        let (status, ..) = invoked(word, Some(INSTANCE));
        assert_eq!(status, Some(DONE), "{word:?}");
    }
    let (opens, (_, writes)) = (table.opens(), table.calls());
    let held = OwnerLock::acquire(&state).expect("the owner lock");
    let owned = format!(
        "kestrike-owner: nominate: the premise of this run: {PREMISE}\nkestrike-owner: nominate: the limit \
         of this run: {LIMIT}\nkestrike-owner: nominate: what starts the takeover of this run: \
         {STARTED}\nkestrike-owner: nominate: the shard's record names host 7 owner, which is \
         not the other owner host the configuration lists\n"
    );
    let before = snapshot([&files, &state]);
    assert_eq!(nominate(&words), failed(&owned));
    let after = snapshot([&files, &state]);
    drop(held);
    assert_eq!((table.opens(), table.calls().1), (opens + 1, writes));
    let stood = |entries: &[(PathBuf, u32, Vec<u8>)], entry| entries.contains(entry);
    let new = after.iter().filter(|&entry| !stood(&before, entry));
    let new: Vec<&Path> = new.map(|(path, ..)| path.as_path()).collect();
    assert_eq!(new, [state.join("nominate-watermark")]);
    assert!(before.iter().all(|entry| stood(&after, entry)));
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }

    // A pair's second owner host: its configuration lists host 3 below host 7, and the table holds
    // the seed of host 3 over this host's volume, so this host's attach entry would be the
    // volume's second, under incarnation 2. In the first row `init` runs behind host 3's line and
    // signs incarnation 2. In the second it runs ahead of that line and signs 1, where the list
    // ranks the host second all the same.
    const FORMER: &str = "i-0aaaaaaaaaaaaaaa0";
    let unserved = "kestrike-owner: nominate: the standby's attach record: Conflict\n";
    let another = "kestrike-owner: nominate: this host's attach entry enrolls under another \
                   incarnation than its assignment signs\n";
    for (row, ahead, signs, last) in [
        ("nominate-signed", false, 2, unserved),
        ("nominate-ranked", true, 1, another),
    ] {
        let (files, state, path) = lab_host(row, None);
        let config = path.to_str().expect("a path of text");
        let table = tabled(&state);
        let init = || {
            let (status, ..) = invoked(&["init", "--config", config], Some(INSTANCE));
            assert_eq!(status, Some(DONE), "{row}: init");
        };
        if ahead {
            init();
        }
        let text = std::fs::read_to_string(&path).expect("the configuration");
        let own = format!("host.7={INSTANCE}\n");
        let listed = text.replacen(&own, &format!("host.3={FORMER}\n{own}"), 1);
        assert_ne!(listed, text, "the configuration holds its own owner line");
        std::fs::write(&path, listed).expect("the configuration with a second owner host");
        if !ahead {
            init();
        }
        let signed = lab_unlocked_assignment(&state).expect("the assignment init signed");
        assert_eq!(signed.fields().incarnation.get(), signs, "{row}");
        first_log(&state);
        let mut lock = OwnerLock::acquire(&state).expect("the owner lock");
        let nvme = mapping(DeviceKind::Ebs, 0x8061);
        let former = (
            OwnerHost::new(3).expect("a host number"),
            InstanceId::new(FORMER).expect("an instance ID"),
        );
        let layout = (seed_layout(), 1024);
        let seeded = lab_seed(&mut lock, &nvme, Dynamo(table.clone()), former, layout);
        assert!(seeded.is_ok(), "{row}: {seeded:?}");
        drop(lock);
        let recorded = |table: &Tabled| {
            let read = Dynamo(table.clone()).read(&Key::Volume(volume(&nvme.volume)));
            let item = read.expect("a read").expect("the volume's record");
            VolumeRecord::decode(&item.value).expect("a volume record")
        };
        let hosts = |record: &VolumeRecord| -> Vec<u64> {
            let hosts = record.events.iter().map(|event| event.host.get());
            hosts.collect()
        };
        let before = recorded(&table);
        assert_eq!(
            (before.next, hosts(&before)),
            (1, vec![3]),
            "{row}: the seed's one attach"
        );
        let writes = table.calls().1;
        let (status, out, said) = nominate(&["nominate", "--config", config]);
        assert_eq!((status, out.as_str()), (Some(FAILED), ""), "{row}: {said}");
        assert!(
            said.ends_with(last) && said.lines().count() == 4,
            "{row}: {said}"
        );
        assert_eq!(table.calls().1, writes, "{row}: no write");
        assert_eq!(recorded(&table), before, "{row}");
        for dir in [files, state] {
            std::fs::remove_dir_all(dir).expect("the directory's removal");
        }
    }
}

/// THIS-HOST: with a configuration and a signed assignment that agree, `nominate` still ends at status 1,
/// with no table opened and no report, on a host that is not the assignment's: one whose identity cannot
/// be read, one of another instance, the same instance in another boot than its mappings', and one whose
/// mappings map another volume than the assignment's. The last row writes such mappings over the bind's.
/// A word that held the assignment to the configuration alone opens the table in each row and goes on to
/// the nomination, as it would from a state directory copied to another instance.
#[test]
fn nominate_holds_its_assignment_to_the_running_host_ahead_of_the_table_s_open() {
    let _locks = locking();
    let (files, state, path) = lab_host("nominate-host", None);
    let config = path.to_str().expect("a path of text");
    let table = tabled(&state);
    for word in [
        &["init", "--config", config][..],
        &["reset", "--config", config, "fresh"],
    ] {
        let (status, ..) = invoked(word, Some(INSTANCE));
        assert_eq!(status, Some(DONE), "{word:?}");
    }
    let words = ["nominate", "--config", config];
    let opens = table.opens();
    let other_boot = "6f2a9a1c-0000-4000-8000-000000000002";
    let rows: [(Option<(&str, &str)>, &str); 3] = [
        (None, "the host's instance or its boot cannot be read"),
        (
            Some(("i-0aaaaaaaaaaaaaaa0", BOOT)),
            "the assignment names another instance than this host",
        ),
        (
            Some((INSTANCE, other_boot)),
            "the mappings are not this host's from this boot: Boot",
        ),
    ];
    let failed = |line: &str| {
        let line = format!("kestrike-owner: nominate: {line}\n");
        (Some(FAILED), String::new(), line)
    };
    for (identity, line) in rows {
        assert_eq!(nominate_on(&words, identity), failed(line), "{identity:?}");
    }
    let at = kestrike::bind::mappings_path(&state);
    let bound = Mappings::ruled_at(&state).expect("the bind's mappings");
    let elsewhere = Mappings {
        nvme: bound.nvme.clone().map(|nvme| NvmeBinding {
            volume: "vol-0fedcba9876543210".into(),
            ..nvme
        }),
        ..bound
    };
    elsewhere.write(&at).expect("the other mappings");
    let other = "the mappings map another volume than the assignment's, or none";
    assert_eq!(nominate(&words), failed(other));
    assert_eq!(table.opens(), opens, "no table is opened in any row");
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// BUILT-HERE: with a configuration and a signed assignment that agree, on the assignment's own host,
/// `nominate` ends at status 1 with the answer's one line where the host did not build the program. The
/// case's host shows the binder's reader no instance, so `BuiltHere::ask` refuses it whatever instance the
/// build named. No table is opened, none of the three premise lines is written, nothing is reported and
/// no entry of either directory changes. A word that stated that it opens no device, or that asked behind
/// the table's open, opens the table here.
///
/// The second row asks the running host, which shows that reader its instance where it is a cloud
/// instance. This case's build names no instance, or another where its environment named one, and the
/// word's one line ends with the instance the host shows, with no table opened and no entry changed. A
/// word that wrote the first row's line for every refusal fails it. The row holds nothing on a host
/// that shows no instance, one whose asset tag reads empty among them, and nothing where the build's
/// environment named the running host: the case then says on its standard error that the row held
/// nothing, and which of the two it met.
#[test]
fn nominate_on_a_host_that_did_not_build_it_ends_with_status_1_ahead_of_the_table_s_open() {
    let _locks = locking();
    let (files, state, path) = lab_host("nominate-built", None);
    let config = path.to_str().expect("a path of text");
    let table = tabled(&state);
    for word in [
        &["init", "--config", config][..],
        &["reset", "--config", config, "fresh"],
    ] {
        let (status, ..) = invoked(word, Some(INSTANCE));
        assert_eq!(status, Some(DONE), "{word:?}");
    }
    let before = snapshot([&files, &state]);
    let opens = table.opens();
    // The host's trees are no `sysfs` mount, so the binder's reader takes no instance from them.
    let (host, trees) = identity_host(Some((INSTANCE, BOOT)));
    let words = ["nominate", "--config", config].map(OsString::from);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let status = Nominate {
        store: &opened,
        identity: &|| Some((INSTANCE.to_owned(), BOOT.to_owned())),
        built: &|| BuiltHere::ask(&host),
        running: &|_| false,
        pause: &|_| panic!("a nomination that is refused waits for nothing"),
        out: &mut out,
        err: &mut err,
    }
    .invoked(&words);
    let said = String::from_utf8(err).expect("the line is text");
    assert_eq!((status, out.as_slice()), (Some(FAILED), &[][..]), "{said}");
    assert!(
        said.starts_with("kestrike-owner: nominate: this lab build names "),
        "{said}"
    );
    let act = "and the running host shows no instance: build it on the host that runs it\n";
    assert!(said.ends_with(act) && said.lines().count() == 1, "{said}");
    assert_eq!(table.opens(), opens, "no table is opened");
    assert_eq!(snapshot([&files, &state]), before);
    let system = Host::system();
    // An asset tag that reads empty shows no instance, and the word says so as in the first row.
    let shown = system.shown_instance().filter(|shown| !shown.is_empty());
    // Where the row holds nothing the case says so on its standard error, so that a log shows
    // whether the row ran.
    let held = match (&shown, BuiltHere::ask(&system).is_err()) {
        (Some(_), true) => None,
        (None, _) => Some("the running host shows no instance"),
        (Some(_), false) => Some("this build's environment named the running host"),
    };
    if let Some(why) = held {
        eprintln!("BUILT-HERE: the row of the running host held nothing: {why}");
    }
    if let (Some(shown), None) = (shown, held) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let status = Nominate {
            store: &opened,
            identity: &|| Some((INSTANCE.to_owned(), BOOT.to_owned())),
            built: &|| BuiltHere::ask(&system),
            running: &|_| false,
            pause: &|_| panic!("a nomination that is refused waits for nothing"),
            out: &mut out,
            err: &mut err,
        }
        .invoked(&words);
        let said = String::from_utf8(err).expect("the line is text");
        assert_eq!((status, out.as_slice()), (Some(FAILED), &[][..]), "{said}");
        let opening = "kestrike-owner: nominate: this lab build names ";
        let act =
            format!("and the running host shows {shown}: build it on the host that runs it\n");
        assert!(
            said.starts_with(opening) && said.ends_with(&act) && said.lines().count() == 1,
            "{said}"
        );
        assert_eq!(table.opens(), opens, "no table is opened");
        assert_eq!(snapshot([&files, &state]), before);
    }
    std::fs::remove_dir_all(trees).expect("the host's trees");
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// Three ends of `nominate` at status 1 behind a configuration it accepted and an assignment that
/// verifies, each by its one line, with no report, none of the three lines of a run that reaches the
/// nomination and no watermark log of one. OWN-HOST-ALONE: under a configuration whose own host line and
/// `attachment` name another instance than the assignment's, the word ends by name with no table opened;
/// one that named whatever instance the configuration lists goes on to the table. A table whose open is
/// refused ends the word with the open's words, behind that one open and no request; a word that wrote
/// its three lines ahead of the open prints them here. And a state directory with no mappings file ends
/// the word with the mappings' refusal and no table opened; a word that took an unread file for mappings
/// that map no volume names the volume instead.
#[test]
fn nominate_ends_at_status_1_by_name_for_another_listed_instance_a_shut_table_and_absent_mappings()
{
    let _locks = locking();
    let (files, state, path) = lab_host("nominate-short", None);
    let config = path.to_str().expect("a path of text");
    let table = tabled(&state);
    for word in [
        &["init", "--config", config][..],
        &["reset", "--config", config, "fresh"],
    ] {
        let (status, ..) = invoked(word, Some(INSTANCE));
        assert_eq!(status, Some(DONE), "{word:?}");
    }
    let words = ["nominate", "--config", config];
    let failed = |line: &str| {
        let line = format!("kestrike-owner: nominate: {line}\n");
        (Some(FAILED), String::new(), line)
    };
    let log = state.join("nominate-watermark");
    const OTHER: &str = "i-0fedcba9876543210";
    let text = std::fs::read_to_string(&path).expect("the configuration");
    let listed = text.replace(INSTANCE, OTHER);
    assert_eq!(
        listed.matches(OTHER).count(),
        2,
        "the attachment and the own host line"
    );
    std::fs::write(&path, listed).expect("the configuration");
    let (opens, calls) = (table.opens(), table.calls());
    let another =
        "the assignment names another instance than the configuration lists for its own host";
    assert_eq!(nominate(&words), failed(another));
    assert_eq!((table.opens(), table.calls()), (opens, calls));
    std::fs::write(&path, text).expect("the configuration");
    table.set_away(false, true);
    assert_eq!(nominate(&words), failed(SHUT));
    assert_eq!((table.opens(), table.calls()), (opens + 1, calls));
    table.set_away(false, false);
    std::fs::remove_file(kestrike::bind::mappings_path(&state)).expect("the mappings' removal");
    let absent =
        "the mappings: Io(Os { code: 2, kind: NotFound, message: \"No such file or directory\" })";
    assert_eq!(nominate(&words), failed(absent));
    assert_eq!((table.opens(), table.calls()), (opens + 1, calls));
    assert!(!log.exists(), "{}", log.display());
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// A standard error that takes `self.0` writes whole and refuses each write behind them, and whose flush
/// fails where `self.1` is set, as a closed pipe's and a full disk's do.
struct Closing(usize, bool);

impl Write for Closing {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = (self.0.checked_sub(1)).ok_or(ErrorKind::BrokenPipe)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.1 {
            true => Err(ErrorKind::StorageFull.into()),
            false => Ok(()),
        }
    }
}

/// PREMISE-AHEAD, LIMIT-AHEAD: where standard error refuses the write of the premise, the limit and what
/// starts the takeover, and where it takes that write and fails its flush, `nominate` ends at status 1
/// with no nomination started: no read and no write reaches the table it opened, and the state directory
/// holds no watermark log of a nomination. The host is one a seed named owner, on which a nomination that
/// starts reads the shard's record and ends with its refusal. A word that dropped the stream's error goes
/// on to that read and records that log in each row.
///
/// The third row's stream is the one the process's own invocation builds ([`super::nominate::checked`]),
/// over a descriptor that is open for reading alone, whose write the kernel refuses; over one that is
/// open for writing the same stream takes a line. A stream that answered the first descriptor with
/// success, as the process's own handles do, would start the nomination in that row. The row shows the
/// stream, and not that the invocation hands it on: no plain case reaches the three lines through the
/// process's own entry, whose table's open stands ahead of them.
#[test]
fn nominate_starts_no_nomination_behind_a_standard_error_that_refused_its_three_lines() {
    let _locks = locking();
    let (files, state, path) = lab_host("nominate-unsaid", None);
    let config = path.to_str().expect("a path of text");
    let table = tabled(&state);
    for word in [
        &["init", "--config", config][..],
        &["reset", "--config", config, "fresh"],
    ] {
        let (status, ..) = invoked(word, Some(INSTANCE));
        assert_eq!(status, Some(DONE), "{word:?}");
    }
    let words = ["nominate", "--config", config].map(OsString::from);
    let null = |writing: bool| {
        let mut options = std::fs::OpenOptions::new();
        let opened = options.read(!writing).write(writing).open("/dev/null");
        opened.expect("the null device")
    };
    let (mut write, mut flush) = (Closing(0, false), Closing(1, true));
    let mut unwritable = super::exercise::checked(&null(false));
    let rows: [(&str, &mut dyn Write); 3] = [
        ("the write", &mut write),
        ("the flush", &mut flush),
        ("a descriptor open for reading alone", &mut unwritable),
    ];
    for (row, err) in rows {
        let (opens, calls, mut out) = (table.opens(), table.calls(), Vec::new());
        let status = Nominate {
            store: &opened,
            identity: &|| Some((INSTANCE.to_owned(), BOOT.to_owned())),
            built: &|| Ok(BuiltHere::no_device()),
            running: &|_| false,
            pause: &|_| panic!("a nomination that was not started waits for nothing"),
            out: &mut out,
            err,
        }
        .invoked(&words);
        assert_eq!((status, out.as_slice()), (Some(FAILED), &[][..]), "{row}");
        assert_eq!((table.opens(), table.calls()), (opens + 1, calls), "{row}");
        let log = state.join("nominate-watermark");
        assert!(!log.exists(), "{row}: {}", log.display());
    }
    let mut writable = super::exercise::checked(&null(true));
    let taken = writable.write_all(b"a line\n");
    assert!(taken.and_then(|()| writable.flush()).is_ok());
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// The word's report, written out: the volume, the incarnation of the child that serves, the tick of its
/// service, the `(g, owner, E)` of the last witness's target and what the call did with the fence's
/// mark, in that order, and `witness=none` for a nomination that wrote no witness. The three numbers of
/// the target differ from one another and from the two of the child, so a report with fields in another
/// order, or with a member of the target left out, fails. The field `fence` stands at the line's end
/// and holds the door's word as it is handed over, in three rows: `written`, `standing` and `none`. A
/// report that ended at the witness, as one did that read alike for every end of the fence, fails each
/// row. The case holds the line's text and runs no nomination: no case runs the word to status 0.
///
/// The child the report names is the record's newest child that serves, where its `start` line names
/// the nomination's volume. Two records hold one child each, which serves and runs: the child of the
/// nomination's volume is named by its incarnation and by the tick of its first `Serving` status, and
/// the child of another volume is none, so the word waits on over it. A look that took the newest
/// serving child whatever volume its start names takes the second record's child, and the report then
/// prints the nomination's volume beside another volume's incarnation.
#[test]
fn nominate_s_report_names_the_volume_the_child_and_the_last_witness_s_target_in_that_order() {
    use kestrike::failover::detect::host::Revalidated;
    use kestrike::failover::retire::Target;
    let witness = Revalidated {
        shard: shard(1),
        target: Target {
            generation: ShardGeneration::new(7).expect("a generation"),
            owner: kestrike::failover::records::Host::new(11).expect("a host"),
            attempts: 3,
        },
        until_us: 9,
    };
    let child = (5, 4_000_123);
    assert_eq!(
        crate::nominate::reported(volume(SERVED), child, Some(&witness), "written"),
        "nominate volume=vol-0123456789abcdef0 incarnation=5 serving_us=4000123 witness=7.11.3 \
         fence=written\n"
    );
    assert_eq!(
        crate::nominate::reported(volume(SERVED), child, Some(&witness), "standing"),
        "nominate volume=vol-0123456789abcdef0 incarnation=5 serving_us=4000123 witness=7.11.3 \
         fence=standing\n"
    );
    assert_eq!(
        crate::nominate::reported(volume(SERVED), child, None, "none"),
        "nominate volume=vol-0123456789abcdef0 incarnation=5 serving_us=4000123 witness=none \
         fence=none\n"
    );
    let look = |named: &str| {
        let record = format!(
            "start volume={named} incarnation=5 at_us=100 pid=41 started=9 command=owner run\n\
             status volume={named} incarnation=5 at_us=4000123 phase=Serving\n"
        );
        let runs = kestrike::bind::supervise::runs(record.as_bytes());
        crate::nominate::service(&runs, &|_| true, volume(SERVED))
    };
    assert_eq!(look(SERVED), Some(child));
    assert_eq!(look(MADE), None, "a serving child of another volume");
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

/// Seeds the table of `state`'s cell as a cycle's start does, with the served volume's record and shard 1's
/// at generation 1 under host 7, and adds through the store session's client what the act words' rows read:
/// a volume the shard's replacement made, a stray volume of the shard, a volume of another shard, and the
/// receipt of the replacement toward generation 2.
fn seed_records(state: &Path) {
    first_log(state);
    let mut lock = OwnerLock::acquire(state).expect("the owner lock");
    let (nvme, table) = (mapping(DeviceKind::Ebs, 0x8061), tabled(state));
    let (layout, namespace) = (seed_layout(), table.namespace());
    let seeded = lab_seed(
        &mut lock,
        &nvme,
        Dynamo(table.clone()),
        own_host(),
        (layout, 1024),
    );
    assert_eq!(seeded, Ok(SEEDED.to_owned()));
    let opened = lab_store(&mut lock, &nvme, Dynamo(table), 0);
    let (_, mut client, (own, _)) = opened.expect("the store's client");
    let generation = |number| ShardGeneration::new(number).expect("a generation");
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
        record(MADE, VolumeState::Provisioning, 1),
        record(STRAY, VolumeState::Active, 1),
        record(OTHERS, VolumeState::Active, 2),
    ] {
        let key = Key::Volume(held.volume);
        client.create(key, held).expect("a volume record");
    }
    let receipt = Receipt {
        request: Request {
            namespace,
            shard: own,
            generation: generation(2),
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
    // A file of several owners, under a held owner lock and then with the lock free: each word names the
    // key ahead of the lock and of the table's open. A word that read no count of owners would end at the
    // held lock with status 1, and with the lock free it would open the table of a drive whose owners keep
    // the file store.
    let text = std::fs::read_to_string(config).expect("the configuration");
    let two = text.replace("port=4000\n", "port=4000\nowners=2\n");
    assert_ne!(two, text, "the fixture's port line");
    std::fs::write(config, two).expect("the configuration");
    let mut held = Some(OwnerLock::acquire(&state).expect("the owner lock"));
    for lock in ["held", "free"] {
        for (word, count) in [("retire", &[][..]), ("abandon", &["--others", "0"])] {
            let line = [word, "--config", config, "--shard", "1", "--volume", MADE];
            let several = format!(
                "kestrike-owner: {word}: the configuration is refused: owners=2: the word acts on the \
                 table's records of one owner, and several owners keep the file store\n"
            );
            let ended = invoked(&[&line, count].concat(), Some(INSTANCE));
            let refused = (Some(REFUSED), String::new(), several);
            assert_eq!(ended, refused, "{word}, the lock {lock}");
        }
        assert_eq!(tabled(&state).opens(), 0, "the lock {lock}: no open");
        drop(held.take());
    }
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// `retire` and `abandon` run over the store their configuration names, here the double over the table of
/// the case's state directory, and each prints one line with its records' versions. A state directory whose
/// assignment does not verify opens no store: the table is sent no request and no watermark log is made.
/// Over a verified directory that holds no watermark log each word ends with status 1 and the open's
/// refusal, reads and writes no record and makes no log. A held lock refuses each word with nothing
/// changed. Behind a seed, the rows run the acts over the records
/// the seed and the case left.
#[test]
fn the_act_words_run_over_the_configuration_s_store_and_report_its_versions() {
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
    let (table, log) = (tabled(&state), state.join("watermark"));
    for (status, _, err) in [retire("1", STRAY), abandon(MADE, "0")] {
        assert_eq!(status, Some(FAILED));
        assert!(err.contains(": the assignment: "), "{err}");
        let opened = (table.opens(), table.calls(), log.exists());
        let none = "an unverified assignment opens no store";
        assert_eq!(opened, (0, (0, 0), false), "{none}");
    }
    let (status, ..) = invoked(&["init", "--config", config], Some(INSTANCE));
    assert_eq!(status, Some(DONE));
    // Over the verified directory with no watermark log each word ends with the open's refusal: it reads
    // and writes no record and makes no log. A word that wrote a first log would go on to its records.
    assert_eq!(retire("1", STRAY), failed(&format!("retire: {UNSEEDED}")));
    assert_eq!(abandon(MADE, "0"), failed(&format!("abandon: {UNSEEDED}")));
    assert_eq!((table.calls(), log.exists()), ((0, 0), false));
    seed_records(&state);
    let held = OwnerLock::acquire(&state).expect("the owner lock");
    let before = (snapshot([&files, &state]), table.calls());
    let locked = "refused: the state directory's lock is held";
    assert_eq!(retire("1", STRAY), failed(&format!("retire: {locked}")));
    assert_eq!(abandon(MADE, "0"), failed(&format!("abandon: {locked}")));
    assert_eq!((snapshot([&files, &state]), table.calls()), before);
    drop(held);
    // On a host that reads as another instance the state directory's mappings are not this host's, as in a
    // directory copied from another host, where the host shows another boot as well: under the mappings'
    // own boot and under a later one each word ends with status 1 and a line that says another instance
    // wrote the mappings, ahead of the table's open. A word that held the mappings to no host would open a
    // session on the table both hosts read, and so would one that compared the instance only under the
    // mappings' own boot, or only under another.
    let later = "6f2a9a1c-0000-4000-8000-000000000002";
    let opens = table.opens();
    for boot in [BOOT, later] {
        for (word, count) in [("retire", &[][..]), ("abandon", &["--others", "0"])] {
            let line = [word, "--config", config, "--shard", "1", "--volume", STRAY];
            let unheld =
                format!("{word}: the mappings were written on another instance than this host's");
            let copied = Some(("i-0fedcba9876543210", boot));
            let ended = invoked_in(&[&line, count].concat(), copied);
            assert_eq!(ended, failed(&unheld), "{word}, on boot {boot}");
        }
    }
    // A host whose instance or boot does not read gives the word nothing to hold the mappings to: each word
    // ends with status 1 and says so.
    for (word, count) in [("retire", &[][..]), ("abandon", &["--others", "0"])] {
        let line = [word, "--config", config, "--shard", "1", "--volume", STRAY];
        let unread = format!("{word}: the host's instance or its boot cannot be read");
        let ended = invoked(&[&line, count].concat(), None);
        assert_eq!(ended, failed(&unread), "{word}");
    }
    let unopened = (snapshot([&files, &state]), table.calls(), table.opens());
    assert_eq!(unopened, (before.0, before.1, opens), "no open, no request");
    let unwritten = "volume record read at 1, not written; shard record read at 1, not written";
    // On this instance in a later boot each word runs to its own end over the records: the words open no
    // device, so a host that started again retires and abandons by the receipt it holds. A word that held
    // the mappings to the boot would end here with the mappings' line and open no session.
    let later = Some((INSTANCE, later));
    let named = [
        "retire", "--config", config, "--shard", "1", "--volume", SERVED,
    ];
    let ended = invoked_in(&named, later);
    assert_eq!(
        ended,
        failed(&format!("retire: refused Named: {unwritten}"))
    );
    let stale = [
        "abandon", "--config", config, "--shard", "1", "--volume", STRAY, "--others", "1",
    ];
    let receipt = format!("receipt read at 1, not written; attempt 1 recorded {MADE}");
    let stood = format!("volume record not read; shard record not read; {receipt}");
    let ended = invoked_in(&stale, later);
    assert_eq!(ended, failed(&format!("abandon: refused Stale: {stood}")));
    assert_eq!(table.opens(), opens + 2, "each word opened its session");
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
    // A table that opens and then does not answer: each word ends with status 1 and the read it sent, and
    // sends no write. A word that took an unanswered read for an absent record would go on to its writes.
    table.set_away(true, false);
    let asked = table.calls().1;
    assert_eq!(
        retire("1", STRAY),
        failed(&format!("retire: failed Store(Unavailable): {unread}"))
    );
    assert_eq!(
        abandon(MADE, "0"),
        failed(&format!(
            "abandon: failed Store(Unavailable): {unread}; receipt not read"
        ))
    );
    assert_eq!(table.calls().1, asked, "no write is sent");
    table.set_away(false, false);
    for dir in [files, state] {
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
            store: &opened,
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
