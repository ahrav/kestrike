//! The acting start of a lab build, run as a child process over stand-ins of the store's table and of the
//! provider. The target compiles to no case in a build without the lab cfg, which compiles no acting start.
//!
//! Each case re-executes this test binary as its child: under [`CHILD`], on the command line a parent starts it
//! with ([`child_of`]), the case `child` calls `act::lab::serve`, the start of a lab build whose configuration
//! holds `lab_acts`, over an in-memory table, a zone of six hosts with its two listings, a source of sealed
//! host reports and an attacher, and exits with the run's code. The case gives the start's four premises as
//! values: the fence mark's writer, the report source, the judgment over the hosts' words, and a qualification
//! of an assignment the case signs for
//! the configuration's zone. The child reads no clock of the host: its loop clock stands at the microsecond the
//! last pause asked for, a microsecond further at each reading, and its pause moves it to the asked deadline.
//! The child logs each provider call with that clock into `calls.json` and the table's last items beside it.
//!
//! The zone is the one the kernel crate's own cases reach with an enrolled standby (`zone_loop_tests`): shard 1
//! on `vol-a1`, owned by host 2 at generation 3 and attempt 1, with host 1 its named standby and both
//! attached. `fixtures/fenced-zone.json` holds the store's five items of that zone as stored, one sealed report
//! of each host, and the report of host 1 whose entry of the shard is a takeover refused `Unfenced`; the child
//! decodes each report under its host's key and seals its host state and entries anew at each round.

#![cfg(kestrike_lab)]

#[path = "../src/fixture.rs"]
mod fixture;

#[path = "../../kestrike/src/scratch.rs"]
#[allow(
    dead_code,
    reason = "the fixture makes its directories under the system temporary directory with `own_dir` alone"
)]
mod scratch;

#[path = "../../kestrike/src/bind/local_fs.rs"]
mod local_fs;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::num::NonZeroU64;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::rc::Rc;

use fixture::Scratch;
use kestrike::failover::acting_loop::ActingLoop;
use kestrike::failover::assignment::{self, ASSIGNMENT_BYTES};
use kestrike::failover::attachments::{ControlPlane, InstanceId, Unlisted};
use kestrike::failover::loss::{Cause, Phase, Receipt, Request};
use kestrike::failover::records::{
    EventKind, Host, Namespace, Record, ShardRecord, VolumeId, VolumeRecord,
};
use kestrike::failover::report::{HostState, Reader, ReportKey, VolumeEntry, Writer};
use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::directory::{Directory, ReconcilerProjection};
use kestrike::failover::zone_loop::evidence::{
    Instance, InstanceState, ListedVolumeState, StatusCheck, VolumeCondition, VolumeStatus,
};
use kestrike::failover::zone_loop::sources::{
    AttachRefusal, AttachReply, Attacher, DetachReply, InstanceSource, ListedVolume, ReportSource,
    Unreachable, VolumeSource, Witness,
};
use kestrike::host::BuiltHere;
use kestrike::net::ownership::ShardGeneration;
use kestrike::storage::store::dynamo::{Exchange, Fault};
use kestrike::storage::store::{Item, Version, Write};
use kestrike_aws::CallFaults;
use kestrike_reconciler::act::Words;
use kestrike_reconciler::act::lab::{self, Own, Start};
use kestrike_reconciler::sources::Refused;
use kestrike_reconciler::{act, config, signal};
use serde_json::{Value, json};

const CHILD: &str = "KESTRIKE_RECONCILER_ACTS_CHILD";
const SCENARIO: &str = "KESTRIKE_RECONCILER_ACTS_SCENARIO";
const FENCED: &str = include_str!("fixtures/fenced-zone.json");
/// The same zone with a second shard on `vol-a2`, owned by host 3 and attached to it alone, with no standby.
const FENCED_TWO: &str = include_str!("fixtures/fenced-zone-two-shards.json");

/// Whether `scenario` runs over the zone of two shards.
fn two_shards(scenario: &str) -> bool {
    matches!(
        scenario,
        "create-refused" | "attach-refused" | "receipt-pending" | "receipt-held"
    )
}

/// Whether `scenario`'s directory lists two shards.
fn lists_two(scenario: &str) -> bool {
    two_shards(scenario) || scenario == "absent-record"
}

fn fenced(scenario: &str) -> Value {
    let text = match two_shards(scenario) {
        true => FENCED_TWO,
        false => FENCED,
    };
    serde_json::from_str(text).unwrap()
}

const S: u64 = 1_000_000;
const TICK_US: u64 = 10 * S;
const REPORT_PERIOD_US: u64 = 10 * S;
/// `detach_settle_us` at its default, which the configuration of each case leaves.
const SETTLE_US: u64 = 300 * S;
/// The loop clock's first reading.
const START_US: u64 = 1_000 * S;
/// The round behind which the owner host is lost.
const LOSS_ROUND: u64 = 4;
const OWNER: u64 = 2;
const STANDBY: u64 = 1;
const HOSTS: u64 = 6;
const VOLUME: &str = "vol-a1";
const VOLUME_TWO: &str = "vol-a2";
const NAME: &str = "zz-fixture-1a";
const NAMESPACE: Namespace = Namespace::new(*b"simulated-store1").unwrap();

fn instance(host: u64) -> String {
    format!("i-0000000{host}")
}

fn unhex(text: &str) -> Vec<u8> {
    let digit = |byte: u8| (byte as char).to_digit(16).unwrap() as u8;
    let pairs = text.as_bytes().as_chunks::<2>().0.iter();
    pairs
        .map(|pair| (digit(pair[0]) << 4) | digit(pair[1]))
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn host_key(fenced: &Value, host: u64) -> [u8; 32] {
    let key = fenced["host_keys"][host.to_string()].as_str().unwrap();
    unhex(key).try_into().unwrap()
}

/// How the provider's lists of the owner's attachment read behind its detach.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lists {
    True,
    /// Every list of one round, a settle time and ten rounds behind the detach, shows the detached instance.
    WrongOnce,
    /// Every list shows the detached instance.
    WrongAlways,
}

/// The zone behind the stand-ins: what the provider lists and what the hosts report, with each provider call
/// in arrival order as `(call, loop clock)`.
struct World {
    now: Rc<Cell<u64>>,
    round: u64,
    /// Whether the owner host's instance stopped and its reports ended, and the standby reports its refused
    /// takeover.
    lost: bool,
    /// Whether the owner's instance lists `Terminated` once `lost`; it lists `Running` otherwise.
    terminates: bool,
    /// Whether the standby's report holds its refused takeover once `lost`.
    refuses: bool,
    /// The instances each volume is attached to, by the volume's name.
    attached: BTreeMap<String, Vec<String>>,
    /// Whether the second shard's volume lists in state `error` with the status `impaired`.
    lost_volume: bool,
    /// Whether the provider refuses each attach request, as it does for a role with no right to attach.
    refuses_attach: bool,
    lists: Lists,
    /// The loop clock of the first detach that landed.
    detached_us: Option<u64>,
    /// The detach requests still to go unanswered: each returns `Unknown` and detaches nothing.
    unanswered: u32,
    /// The lists that showed the detached instance.
    wrong_reads: Cell<u32>,
    calls: Vec<(String, u64)>,
}

impl World {
    fn log(&mut self, call: String) {
        self.calls.push((call, self.now.get()));
    }

    /// The instances a list of `volume` shows at this reading of the clock.
    fn listed(&self, volume: &str) -> Vec<String> {
        let mut listed = self.attached[volume].clone();
        let owner = instance(OWNER);
        let wrong = match (self.lists, self.detached_us) {
            (Lists::WrongAlways, Some(_)) => true,
            (Lists::WrongOnce, Some(detached_us)) => {
                let from = detached_us + SETTLE_US + 10 * TICK_US;
                (from..from + TICK_US).contains(&self.now.get())
            }
            _ => false,
        };
        if wrong && volume == VOLUME && !listed.contains(&owner) {
            self.wrong_reads.set(self.wrong_reads.get() + 1);
            listed.insert(0, owner);
        }
        listed
    }
}

type Shared = Rc<RefCell<World>>;

/// The store's table: items by key, a conditional write applied as the exchange's contract states it, and each
/// write's key in arrival order. It plays another loop's part on the record of the zone's acting loop where
/// the scenario has one.
struct Table {
    items: BTreeMap<String, Item>,
    writes: Vec<String>,
    now: Rc<Cell<u64>>,
    /// Each read and write of the record of the zone's acting loop, in arrival order: what it met, and the
    /// loop clock.
    holds: Vec<(String, u64)>,
    /// Whether another loop creates the record behind this table's first answer that it holds none.
    races: bool,
    /// The write of the record, counted from 1, whose reply does not come, and whether that write lands.
    unanswered: Option<(usize, bool)>,
}

/// The key of the record of the acting loop of the cases' zone.
const ACTING: &str = "acting#1";

/// The record's value where host `holder` holds the zone.
fn acting(holder: u64) -> Vec<u8> {
    let holder = Host::new(holder).unwrap();
    let record = ActingLoop {
        zone: Zone(1),
        holder,
    };
    record.encode()
}

struct TableHandle(Rc<RefCell<Table>>);

impl Exchange for TableHandle {
    fn get(&mut self, key: &str) -> Result<Option<Item>, Fault> {
        let mut table = self.0.borrow_mut();
        let item = table.items.get(key).cloned();
        if key == ACTING {
            let met = item.as_ref().map(|item| format!("v{}", item.version.get()));
            let (met, at) = (met.unwrap_or("absent".to_owned()), table.now.get());
            table.holds.push((format!("get {met}"), at));
            if item.is_none() && std::mem::take(&mut table.races) {
                let other = Item {
                    version: Version::FIRST,
                    value: acting(6),
                };
                table.items.insert(key.to_owned(), other);
            }
        }
        Ok(item)
    }

    fn write(&mut self, key: &str, write: &Write) -> Result<Version, Fault> {
        let mut table = self.0.borrow_mut();
        table.writes.push(key.to_owned());
        let at = table.now.get();
        let puts = table.holds.iter().filter(|(met, _)| met.starts_with("put"));
        let nth = puts.count() + 1;
        let silent = (key == ACTING).then_some(table.unanswered).flatten();
        let silent = silent.filter(|(unanswered, _)| *unanswered == nth);
        let held = table.items.get(key).map(|item| item.version);
        let refused = || Fault::Error("ConditionalCheckFailedException".to_owned());
        let (version, value) = match (write, held) {
            (Write::Create(value), None) => (Version::FIRST, value),
            (Write::Exact { expect, value }, Some(held)) if held == *expect => {
                (expect.next().unwrap(), value)
            }
            _ => {
                if key == ACTING {
                    table.holds.push(("put lost".to_owned(), at));
                }
                return Err(refused());
            }
        };
        if let Some((_, lands)) = silent {
            table.holds.push(("put unanswered".to_owned(), at));
            if !lands {
                return Err(Fault::Transport);
            }
        } else if key == ACTING {
            table.holds.push((format!("put v{}", version.get()), at));
        }
        let value = value.clone();
        table.items.insert(key.to_owned(), Item { version, value });
        match silent {
            Some(_) => Err(Fault::Transport),
            None => Ok(version),
        }
    }

    fn namespace(&self) -> Namespace {
        NAMESPACE
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

struct Instances(Shared);

impl InstanceSource for Instances {
    fn instances(&mut self, _: Zone) -> Result<Vec<Instance>, Unlisted> {
        let world = self.0.borrow();
        let row = |host: u64| Instance {
            instance: InstanceId::new(&instance(host)).unwrap(),
            state: match host == OWNER && world.lost && world.terminates {
                true => InstanceState::Terminated,
                false => InstanceState::Running,
            },
            system_check: StatusCheck::Ok,
            instance_check: StatusCheck::Ok,
        };
        Ok((1..=HOSTS).map(row).collect())
    }
}

impl Refused for Instances {
    fn refused(&self) -> Option<String> {
        None
    }
}

struct Volumes(Shared);

impl VolumeSource for Volumes {
    fn volumes(&mut self, _: Zone) -> Result<Vec<ListedVolume>, Unlisted> {
        let world = self.0.borrow();
        let row = |volume: &String| {
            let lost = world.lost_volume && volume == VOLUME_TWO;
            ListedVolume {
                volume: VolumeId::new(volume).unwrap(),
                condition: match lost {
                    true => VolumeCondition {
                        state: ListedVolumeState::Error,
                        status: VolumeStatus::Impaired,
                    },
                    false => VolumeCondition {
                        state: ListedVolumeState::InUse,
                        status: VolumeStatus::Ok,
                    },
                },
                attachments: world.listed(volume),
                units: 1 << 32,
                layout: None,
            }
        };
        Ok(world.attached.keys().map(row).collect())
    }
}

impl Refused for Volumes {
    fn refused(&self) -> Option<String> {
        None
    }
}

/// The provider's attach and detach requests.
struct Calls(Shared);

impl Attacher for Calls {
    fn attach(&mut self, volume: VolumeId, instance: InstanceId) -> AttachReply {
        let mut world = self.0.borrow_mut();
        world.log(format!(
            "AttachVolume {} {}",
            volume.as_str(),
            instance.as_str()
        ));
        if world.refuses_attach {
            return AttachReply::Refused(AttachRefusal::Other);
        }
        let attached = world.attached.get_mut(volume.as_str()).unwrap();
        attached.push(instance.as_str().to_owned());
        AttachReply::Accepted
    }

    fn detach(&mut self, witness: Witness<'_>) -> DetachReply {
        let mut world = self.0.borrow_mut();
        let (volume, instance) = (witness.volume(), witness.instance());
        world.log(format!(
            "DetachVolume {} {}",
            volume.as_str(),
            instance.as_str()
        ));
        if world.unanswered > 0 {
            world.unanswered -= 1;
            return DetachReply::Unknown;
        }
        let attached = world.attached.get_mut(volume.as_str()).unwrap();
        attached.retain(|listed| listed != instance.as_str());
        let now = world.now.get();
        if volume.as_str() == VOLUME {
            world.detached_us.get_or_insert(now);
        }
        DetachReply::Accepted
    }
}

/// The provider's list of one volume's attachments.
struct Attachments(Shared);

impl ControlPlane for Attachments {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        let mut world = self.0.borrow_mut();
        world.log(format!("DescribeVolumes {}", volume.as_str()));
        Ok(world.listed(volume.as_str()))
    }
}

/// The zone's hosts as a report source: at each read, each host that runs seals its host state and entries anew,
/// one report period on, and a host that stopped keeps its last publication. Behind the loss the standby's
/// report holds its refused takeover where the scenario has it refuse.
struct Hosts {
    world: Shared,
    writers: BTreeMap<u64, Writer>,
    healthy: BTreeMap<u64, (HostState, Vec<VolumeEntry>)>,
    refused: (HostState, Vec<VolumeEntry>),
    published: BTreeMap<u64, Vec<u8>>,
    elapsed_us: u64,
}

impl Hosts {
    fn new(world: Shared, fenced: &Value) -> Self {
        let decoded = |host: u64, sealed: &Value| {
            let key = ReportKey::derive(&host_key(fenced, host));
            let sealed = unhex(sealed.as_str().unwrap());
            let report = Reader::default().accept(&sealed, |_| Some(key)).unwrap();
            assert_eq!(report.writer.host.get(), host);
            (report.host, report.entries)
        };
        let period = NonZeroU64::new(REPORT_PERIOD_US).unwrap();
        let writer = |host: u64| {
            let key = host_key(fenced, host);
            Writer::new(Host::new(host).unwrap(), &key, period).unwrap()
        };
        let standby = STANDBY.to_string();
        Self {
            world,
            writers: (1..=HOSTS).map(|host| (host, writer(host))).collect(),
            healthy: (1..=HOSTS)
                .map(|host| (host, decoded(host, &fenced["reports"][host.to_string()])))
                .collect(),
            refused: decoded(STANDBY, &fenced["refused_takeover"][standby]),
            published: BTreeMap::new(),
            elapsed_us: 0,
        }
    }
}

impl ReportSource for Hosts {
    fn latest(&mut self, hosts: &[Host]) -> Vec<Result<Option<Vec<u8>>, Unreachable>> {
        self.elapsed_us += REPORT_PERIOD_US;
        let world = self.world.borrow();
        let mut latest = Vec::with_capacity(hosts.len());
        for host in hosts.iter().map(|host| host.get()) {
            if !(world.lost && host == OWNER) {
                let refuses = world.lost && world.refuses && host == STANDBY;
                let (state, entries) = match refuses {
                    true => &self.refused,
                    false => &self.healthy[&host],
                };
                let writer = self.writers.get_mut(&host).unwrap();
                let sealed = writer.seal(state, entries, self.elapsed_us, self.elapsed_us);
                self.published.insert(host, sealed.unwrap());
            }
            latest.push(Ok(self.published.get(&host).cloned()));
        }
        latest
    }
}

fn sha256(bytes: &[u8]) -> Vec<u8> {
    unhex(&kestrike_aws::sha256_hex(bytes))
}

/// HMAC-SHA256 (RFC 2104) of `message` under `key`.
fn hmac(key: &[u8; 32], message: &[u8]) -> Vec<u8> {
    let padded = |pad: u8| {
        let mut block = [pad; 64];
        for (byte, key) in block.iter_mut().zip(key) {
            *byte ^= key;
        }
        block
    };
    let inner = sha256(&[&padded(0x36)[..], message].concat());
    sha256(&[&padded(0x5c)[..], &inner[..]].concat())
}

/// An assignment of format 3 that names the zone `az`, with its tag under `key`, built field by field as the
/// format's description in `failover::assignment` states it: the version, nine zero-padded identifiers of 64
/// bytes, the 16-byte ID, three counters of 8 bytes, the attachment incarnation, the content and deletion tags,
/// and the HMAC over the 16-byte domain label and the body.
fn signed(key: &[u8; 32], az: &str, host: u64) -> Vec<u8> {
    let mut body = 3u32.to_le_bytes().to_vec();
    let named = instance(host);
    for text in [
        "lab",
        &named,
        VOLUME,
        az,
        "1",
        &named,
        "1",
        "0",
        "attachment-1",
    ] {
        let mut field = [0u8; 64];
        field[..text.len()].copy_from_slice(text.as_bytes());
        body.extend_from_slice(&field);
    }
    body.extend_from_slice(&[1; 16]);
    for counter in [1u64, 1, 0] {
        body.extend_from_slice(&counter.to_le_bytes());
    }
    body.extend_from_slice(&1u32.to_le_bytes());
    body.extend_from_slice(&[1, 0]);
    let tag = hmac(key, &[&b"ebs-assignment01"[..], &body[..]].concat());
    body.extend_from_slice(&tag);
    assert_eq!(body.len(), ASSIGNMENT_BYTES);
    body
}

/// The key the cases' assignments are signed under.
const HOST_KEY: [u8; 32] = [0x5A; 32];

/// Whether the volume record the table holds carries the deposed owner's mark: a `Detach` of the owner that
/// binds no instance, behind the owner's ended entry.
fn marked(table: &Table) -> bool {
    let item = &table.items[&format!("volume#{VOLUME}")];
    let record = VolumeRecord::decode(&item.value).unwrap();
    let of_owner = |kind: EventKind| {
        let mut events = record.events.iter();
        events.position(|event| event.kind == kind && event.host.get() == OWNER)
    };
    match (of_owner(EventKind::Ended), of_owner(EventKind::Detach)) {
        (Some(ended), Some(mark)) => ended < mark && record.events[mark].instance.is_none(),
        _ => false,
    }
}

/// Puts the directory file of `scratch` in place again at version 2, with every other member as it stood.
fn next_directory(scratch: &std::path::Path) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let path = scratch.join("directory.json");
    let mut directory: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    directory["version"] = json!(2);
    let staged = scratch.join(".directory.json.next");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staged)
        .unwrap();
    file.write_all(directory.to_string().as_bytes()).unwrap();
    fs::rename(&staged, &path).unwrap();
}

/// The scratch directory that [`CHILD`] names, where the command line is the one a parent starts the child
/// with, or `None` where it is not.
fn child_of(name: &str) -> Option<PathBuf> {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let scratch = std::env::var_os(CHILD).map(PathBuf::from)?;
    let started = words == [name, "--exact", "--nocapture", "--test-threads", "1"];
    started.then_some(scratch)
}

/// The child process: runs the scenario [`SCENARIO`] names over the scratch directory [`CHILD`] names and exits
/// with the run's code. It runs only where a case started it ([`child_of`]).
#[test]
fn child() {
    let Some(scratch) = child_of("child") else {
        return;
    };
    let scenario = std::env::var(SCENARIO).unwrap();
    let service = config::load(&scratch.join("config.json")).unwrap();
    let fenced = fenced(&scenario);
    let now = Rc::new(Cell::new(START_US));
    let table = Rc::new(RefCell::new(Table {
        items: BTreeMap::new(),
        writes: Vec::new(),
        now: Rc::clone(&now),
        holds: Vec::new(),
        races: scenario == "claim-race",
        unanswered: match scenario.as_str() {
            "unknown-landed" => Some((5, true)),
            "unknown-unlanded" => Some((5, false)),
            _ => None,
        },
    }));
    for (key, item) in fenced["items"].as_object().unwrap() {
        let version = Version::new(item["version"].as_u64().unwrap()).unwrap();
        let value = unhex(item["value"].as_str().unwrap());
        let item = Item { version, value };
        table.borrow_mut().items.insert(key.clone(), item);
    }
    // The record of the zone's acting loop as an earlier run left it: this host's own, or another host's.
    let left = match scenario.as_str() {
        "same-host" => Some((7, STANDBY)),
        "wrong-word" | "right-word" | "late-word" => Some((3, 6)),
        _ => None,
    };
    if let Some((version, holder)) = left {
        let item = Item {
            version: Version::new(version).unwrap(),
            value: acting(holder),
        };
        table.borrow_mut().items.insert(ACTING.to_owned(), item);
    }
    // A receipt that an earlier loop wrote for shard 2, of the generation behind its record's: at its first
    // phase, or issued and under a hold.
    if scenario.starts_with("receipt-") {
        let stored = |key: &str| table.borrow().items[key].value.clone();
        let record = ShardRecord::decode(&stored("shard#2")).unwrap();
        let volume = VolumeRecord::decode(&stored(&format!("volume#{VOLUME_TWO}"))).unwrap();
        let generation = record.generation.get() + 1;
        let held = scenario == "receipt-held";
        let receipt = Receipt {
            request: Request {
                namespace: record.namespace,
                shard: record.shard,
                generation: ShardGeneration::new(generation).unwrap(),
            },
            layout: volume.layout,
            attempt: 1,
            phase: match held {
                true => Phase::Issued,
                false => Phase::Open,
            },
            held,
            released: false,
            fence: None,
            judged: None,
            cause: Cause::Loss,
        };
        let item = Item {
            version: Version::FIRST,
            value: receipt.encode(),
        };
        let mut table = table.borrow_mut();
        table.items.insert("replacement#2".to_owned(), item);
    }
    let quiet = scenario == "silent-running";
    let world: Shared = Rc::new(RefCell::new(World {
        now: Rc::clone(&now),
        round: 0,
        lost: false,
        terminates: !quiet,
        refuses: !quiet,
        attached: match two_shards(&scenario) {
            true => BTreeMap::from([
                (VOLUME.to_owned(), vec![instance(OWNER), instance(STANDBY)]),
                (VOLUME_TWO.to_owned(), vec![instance(3)]),
            ]),
            false => {
                BTreeMap::from([(VOLUME.to_owned(), vec![instance(OWNER), instance(STANDBY)])])
            }
        },
        lost_volume: scenario == "create-refused",
        refuses_attach: scenario == "attach-refused",
        lists: match scenario.as_str() {
            "wrong-once" => Lists::WrongOnce,
            "wrong-always" => Lists::WrongAlways,
            _ => Lists::True,
        },
        detached_us: None,
        unanswered: u32::from(scenario == "unanswered-detach"),
        wrong_reads: Cell::new(0),
        calls: Vec::new(),
    }));
    let rounds: u64 = match scenario.as_str() {
        "wrong-always" => 160,
        "attach-refused" => 260,
        "real-start" => 3,
        scenario if quiet || scenario.starts_with("missing-") => 45,
        "word-fails" | "new-directory" | "unnamed-volume" | "on-owner" => 45,
        "disk-listed" | "absent-record" | "claim-race" | "taken-between" | "wrong-word" => 45,
        "late-word" | "receipt-pending" | "receipt-held" => 45,
        _ => 140,
    };
    let opener = {
        let table = Rc::clone(&table);
        move || Ok((TableHandle(table), || None::<CallFaults>))
    };
    let sources = (Instances(Rc::clone(&world)), Volumes(Rc::clone(&world)));
    let exit = if scenario == "real-start" {
        // The program's own start, over the boot clock: it stops itself behind its third round.
        let rounds = Cell::new(0);
        let wall = || {
            rounds.set(rounds.get() + 1);
            if rounds.get() > 3 {
                // SAFETY: `serve` installed the stop handler ahead of the loop's first round.
                assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
            }
            1_800_000_000 * S
        };
        act::serve(
            &service,
            opener,
            sources.0,
            sources.1,
            signal::boot_us,
            wall,
        )
    } else {
        let clock = || {
            let at = now.get();
            now.set(at + 1);
            Ok(at)
        };
        let wall = || 1_800_000_000 * S + now.get();
        let pause = |until_us: u64, _: &mut dyn FnMut() -> std::io::Result<u64>| {
            let mut world = world.borrow_mut();
            world.round += 1;
            world.lost = world.round >= LOSS_ROUND;
            if matches!(scenario.as_str(), "new-directory" | "late-word")
                && world.round == LOSS_ROUND - 2
            {
                next_directory(&scratch);
            }
            if scenario == "taken-between" && world.round == LOSS_ROUND + 1 {
                // Another loop takes the zone's record behind the round that ended the owner's attach entry.
                let mut table = table.borrow_mut();
                let held = table.items[ACTING].version;
                let taken = Item {
                    version: held.next().unwrap(),
                    value: acting(6),
                };
                table.items.insert(ACTING.to_owned(), taken);
            }
            now.set(now.get().max(until_us));
            // A run ends behind its rounds, or where the owner's mark stands; the run of a refused attach goes
            // on until the provider was asked for one as well.
            let asked = world
                .calls
                .iter()
                .any(|(call, _)| call.starts_with("AttachVolume"));
            let ended = marked(&table.borrow()) && (asked || scenario != "attach-refused");
            Ok(world.round >= rounds || ended)
        };
        let az = match scenario.as_str() {
            "missing-zone" => "zz-fixture-1b",
            _ => NAME,
        };
        let host = match scenario.as_str() {
            "on-owner" => OWNER,
            _ => STANDBY,
        };
        let signed = signed(&HOST_KEY, az, host);
        let assignment = assignment::verify(&signed, &HOST_KEY).unwrap();
        // The judgment's answer, as the case gives it: every listed host's word holds and names the shard's
        // volume, but for host 5's word in the scenario that fails it, from the first directory or from the
        // second, and for the volume in the scenario that leaves it unnamed.
        let words = |directory: &Directory<ReconcilerProjection>| {
            let fails = match scenario.as_str() {
                "word-fails" => true,
                "new-directory" => directory.version() == 2,
                "late-word" => directory.version() == 1,
                _ => false,
            };
            let word = |host: Host| match fails && host.get() == 5 {
                true => Err("its word names zone zz-fixture-1b".to_owned()),
                false => Ok(()),
            };
            let hosts = directory.hosts().iter();
            Words {
                hosts: hosts.map(|entry| (entry.host, word(entry.host))).collect(),
                volumes: match scenario.as_str() {
                    "unnamed-volume" => Vec::new(),
                    scenario if two_shards(scenario) => [VOLUME, VOLUME_TWO]
                        .map(|volume| VolumeId::new(volume).unwrap())
                        .to_vec(),
                    _ => vec![VolumeId::new(VOLUME).unwrap()],
                },
            }
        };
        let start = Start {
            marks: scenario != "missing-mark",
            reports: (scenario != "missing-reports")
                .then(|| Hosts::new(Rc::clone(&world), &fenced)),
            words: (scenario != "missing-words").then_some(words),
            own: Ok(Own::of(&assignment, BuiltHere::no_device())),
            attacher: Calls(Rc::clone(&world)),
            lists: Attachments(Rc::clone(&world)),
        };
        lab::serve(&service, opener, start, sources, (clock, wall), pause)
    };
    let (world, table) = (world.borrow(), table.borrow());
    let items: BTreeMap<&String, Value> = (table.items.iter())
        .map(|(key, item)| (key, json!([item.version.get(), hex(&item.value)])))
        .collect();
    let record = json!({
        "calls": world.calls,
        "writes": table.writes,
        "items": items,
        "rounds": world.round,
        "holds": table.holds,
        "wrong_reads": world.wrong_reads.get(),
        "detached_us": world.detached_us,
        "marked": marked(&table),
    });
    fs::write(scratch.join("calls.json"), record.to_string()).unwrap();
    std::process::exit(i32::from(exit.code()));
}

fn binary(args: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kestrike-reconciler"))
        .args(args)
        .output()
        .unwrap()
}

/// Writes the fenced zone's directory file, the configuration with `lab_acts` and the two files it names into
/// `scratch`, and runs `init` over them. The scenario's zone gives the directory its shards, and the scenario of
/// the program's own start gives the configuration the short tick of a run over the boot clock.
fn configured(scratch: &Scratch, scenario: &str) -> PathBuf {
    let real = scenario == "real-start";
    let fenced = fenced(scenario);
    let key = scratch.path().join("host.key");
    fs::write(&key, HOST_KEY).unwrap();
    fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
    let assignment = scratch.path().join("assignment");
    fs::write(&assignment, signed(&HOST_KEY, NAME, STANDBY)).unwrap();
    let config = scratch.config(|config| {
        config["population_cap"] = json!(8);
        config["lab_acts"] = json!({ "assignment": assignment, "host_key": key });
        // A person's word: the holder that this service's loop takes the zone over from.
        match scenario {
            "wrong-word" => config["lab_acts"]["takes_over"] = json!(5),
            "right-word" | "late-word" => config["lab_acts"]["takes_over"] = json!(6),
            _ => {}
        }
        if real {
            config["tick_us"] = json!(50_000);
            config["report_period_us"] = json!(3_000_001);
        }
    });
    scratch.directory(|directory| {
        let host = |host: u64| {
            json!({
                "host": host, "instance": instance(host), "zone": 1, "partition": host % 3, "color": host % 2,
                "state": "active"
            })
        };
        let layout = json!({ "units": 64, "slots": 3, "slot_units": 3, "entries": 64 });
        let report = |host: u64| hex(&ReportKey::derive(&host_key(&fenced, host)).0);
        let request = |host: u64| hex(&[0xA0 + host as u8; 32]);
        let keys = |key: &dyn Fn(u64) -> String| -> Vec<Value> {
            let each = (1..=HOSTS).map(|host| json!({ "host": host, "key": key(host) }));
            each.collect()
        };
        let shards = 1..=1 + u32::from(lists_two(scenario));
        let shards = shards.map(|shard| json!({ "shard": shard, "layout": layout }));
        directory["hosts"] = json!((1..=HOSTS).map(host).collect::<Vec<_>>());
        directory["shards"] = json!(shards.collect::<Vec<_>>());
        directory["report_keys"] = json!(keys(&report));
        directory["request_keys"] = json!(keys(&request));
        if scenario == "disk-listed" {
            let disk = json!({ "host": 6, "volume": "vol-0000000d", "reach": "instance", "units": 66 });
            directory["format"] = json!(3);
            directory["disks"] = json!([disk]);
        }
    });
    let init = binary(&["init".as_ref(), "--config".as_ref(), config.as_os_str()]);
    let errors = String::from_utf8_lossy(&init.stderr);
    assert_eq!(init.status.code(), Some(0), "{errors}");
    config
}

/// What a child left: its exit code, the lines it wrote on standard error without the program's name, and the
/// record of its calls and of the table.
struct Ran {
    code: Option<i32>,
    lines: Vec<String>,
    record: Value,
}

/// Runs the child of `scenario` over a scratch directory of its own, with no standard input.
fn ran(scenario: &str) -> Ran {
    let scratch = Scratch::new(&format!("acts-{scenario}"));
    configured(&scratch, scenario);
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["child", "--exact", "--nocapture", "--test-threads", "1"])
        .env(CHILD, scratch.path())
        .env(SCENARIO, scenario)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let errors = String::from_utf8(output.stderr).unwrap();
    let named = errors
        .lines()
        .filter_map(|line| line.strip_prefix("kestrike-reconciler: "));
    let lines = named.map(str::to_owned).collect();
    let record = fs::read(scratch.path().join("calls.json"));
    let record = record.unwrap_or_else(|_| panic!("the child left no record:\n{errors}"));
    Ran {
        code: output.status.code(),
        lines,
        record: serde_json::from_slice(&record).unwrap(),
    }
}

const ACTS: &str = "act: lab_acts is set and this start's premises hold, so each round carries its plan out \
                    behind its survey where every host's word for the zone holds and behind its own \
                    acknowledged write of the record acting#1 of the zone's acting loop. A round of a loop \
                    whose record another took can still be out at the provider for one tick and one call, so \
                    zone zz-fixture-1a rests on one reconciler a zone as well, which a person confirms at step \
                    2 of RB-activation and step 3 of RB-control-plane";
const PLANS: &str = "act: lab_acts is set and this start plans only: ";
const HELD: &str = "act: the round's plan is not carried out: ";

impl Ran {
    /// Each line of a step's answer, as `(answer, at_us)`: the text between `act: ` and the line's `at_us=`,
    /// and the reading behind it.
    fn steps(&self) -> Vec<(&str, u64)> {
        let acts = self
            .lines
            .iter()
            .filter_map(|line| line.split_once(": act: step "));
        let parted = acts.map(|(_, step)| step.rsplit_once(" at_us=").unwrap());
        parted
            .map(|(answer, at_us)| (answer, at_us.parse().unwrap()))
            .collect()
    }

    /// The loop clock of each provider call whose text starts with `call`.
    fn calls(&self, call: &str) -> Vec<u64> {
        let calls = self.record["calls"].as_array().unwrap().iter();
        let named = calls.filter(|row| row[0].as_str().unwrap().starts_with(call));
        named.map(|row| row[1].as_u64().unwrap()).collect()
    }

    /// The lines that open with `text` behind their `tick <n>: ` where they carry one, without it.
    fn opening(&self, text: &str) -> Vec<&str> {
        let bare = self
            .lines
            .iter()
            .map(|line| match line.split_once(": act: ") {
                Some((tick, rest)) if tick.starts_with("tick ") => {
                    &line[line.len() - rest.len() - 5..]
                }
                _ => line.as_str(),
            });
        bare.filter(|line| line.starts_with(text)).collect()
    }

    /// Whether the run wrote nothing to the table and sent the provider no attach and no detach.
    fn wrote_and_asked_nothing(&self) -> bool {
        let writes = self.record["writes"].as_array().unwrap();
        writes.is_empty() && self.asked_nothing()
    }

    fn asked_nothing(&self) -> bool {
        self.calls("AttachVolume").is_empty() && self.calls("DetachVolume").is_empty()
    }

    /// Whether each write of the run is one of the record of the zone's acting loop.
    fn wrote_its_hold_alone(&self) -> bool {
        let writes = self.record["writes"].as_array().unwrap();
        writes.iter().all(|key| key == ACTING)
    }

    /// What each read and write of the record of the zone's acting loop met, in arrival order.
    fn holds(&self) -> Vec<&str> {
        let holds = self.record["holds"].as_array().unwrap().iter();
        holds.map(|row| row[0].as_str().unwrap()).collect()
    }

    /// The holder the table's record of the zone's acting loop names at the run's end, with its version.
    fn holder(&self) -> (u64, u64) {
        let item = &self.record["items"][ACTING];
        let record = ActingLoop::decode(&unhex(item[1].as_str().unwrap())).unwrap();
        (record.holder.get(), item[0].as_u64().unwrap())
    }

    /// Whether the table holds the value of the shard record as the fixture gave it, at any version: the
    /// owner, the standby and the tenure stand.
    fn shard_stands(&self) -> bool {
        let fenced: Value = serde_json::from_str(FENCED).unwrap();
        self.record["items"]["shard#1"][1] == fenced["items"]["shard#1"]["value"]
    }
}

const END: &str = "End shard=1 host=2 volume=vol-a1 answer=Advance reclaim=Ended";
const DETACH: &str = "Detach shard=1 host=2 volume=vol-a1 answer=Advance reclaim=DetachRequested";
const SETTLING: &str = "ReleaseAttach shard=1 host=2 volume=vol-a1 answer=Wait(Settling)";
const MARK: &str = "ReleaseAttach shard=1 host=2 volume=vol-a1 answer=Advance";

/// An owner host stops and its standby reports its takeover refused `Unfenced`: the service ends the owner's
/// attach entry, asks for its detach once, waits out two lists a settle time apart behind the detach's settle
/// time and writes the owner's mark, with no input. A service that carried no plan out, one that marked ahead
/// of the two settled lists and one that sent a second detach each fail here.
#[test]
fn a_lost_owner_is_ended_detached_and_marked_behind_two_settled_lists_with_no_person_s_word() {
    let ran = ran("road");
    assert_eq!(ran.code, Some(0), "{:#?}", ran.lines);
    assert!(
        ran.lines.iter().any(|line| line == ACTS),
        "{:#?}",
        ran.lines
    );
    let steps = ran.steps();
    let answers: Vec<&str> = steps.iter().map(|(answer, _)| *answer).collect();
    assert_eq!(answers, [END, DETACH, SETTLING, MARK], "{:#?}", ran.lines);
    // The first line of the run's record, whole: the owner host taken for lost with its shard, its instance
    // and its volume, and what the service read for it: the verdict, the standby's refused takeover with its
    // age, and the provider's state of the host with the instant of the round whose listing first showed it.
    // A line without the host, the shard or one of the three readings fails here.
    let lost = ran.opening("act: owner host ");
    assert_eq!(lost.len(), 1, "{:#?}", ran.lines);
    let read = "act: owner host 2 of shard 1 taken for lost: instance i-00000002, volume vol-a1, read Conflict; \
                standby host 1 reports kind=Some(Takeover) outcome=Some(Refused) check=Some(Unfenced) \
                age_us=Some(1000000); the provider lists it Terminated, first shown so at_us=";
    let instants = lost[0]
        .strip_prefix(read)
        .and_then(|rest| rest.split_once("; at_us="));
    let instants = instants.and_then(|(shown, at)| Some((shown.parse().ok()?, at.parse().ok()?)));
    let Some((shown_us, lost_us)): Option<(u64, u64)> = instants else {
        panic!("{lost:?}");
    };
    assert_eq!(lost[0], format!("{read}{shown_us}; at_us={lost_us}"));
    assert!(
        LOSS_ROUND * TICK_US <= shown_us && shown_us <= lost_us && lost_us <= steps[0].1,
        "{lost:?} {steps:?}"
    );
    let (detach_us, mark_us) = (steps[1].1, steps[3].1);
    assert!(
        mark_us >= detach_us + 2 * SETTLE_US,
        "{detach_us} {mark_us}"
    );
    assert_eq!(ran.record["marked"], json!(true));
    let detaches = ran.calls("DetachVolume");
    assert_eq!(ran.calls("DetachVolume vol-a1 i-00000002"), detaches);
    assert_eq!(detaches.len(), 1, "{:#?}", ran.record["calls"]);
    assert_eq!(ran.calls("AttachVolume"), [0u64; 0]);
    let writes = ran.record["writes"].as_array().unwrap();
    let fence = |key: &Value| key == "volume#vol-a1" || key == "shard#1" || key == ACTING;
    assert!(writes.iter().all(fence), "{writes:?}");
    assert!(ran.shard_stands());
    let quiet =
        |line: &String| !line.contains("creates no volume") && !line.contains("hands no request");
    assert!(ran.lines.iter().all(quiet), "{:#?}", ran.lines);
    // The stop: the last line names the last call, its answer and the instant of its round's return.
    let ended = format!(
        "act: the service ends with no call of it open at the provider: its last call was DetachVolume vol-a1 \
         i-00000002, answered Accepted, in the round that returned at_us={detach_us}"
    );
    assert_eq!(ran.lines.last(), Some(&ended));
    // The hold: the round's first act stands behind the round's own acknowledged write of the zone's record.
    let holds = ran.holds();
    assert_eq!(holds[..3], ["get absent", "put v1", "put v2"], "{holds:?}");
    assert_eq!(ran.holder().0, STANDBY);
}

/// A start that lacks one premise names it, and that one alone, stays a planner through the owner's loss and
/// ends as a planner does: no write of the table, no attach and no detach. A start that acted on three of four
/// premises fails its row, and so does one that named no premise or another one.
#[test]
fn a_start_that_lacks_one_premise_names_it_and_plans_through_the_owner_s_loss() {
    let rows = [
        (
            "missing-mark",
            "this build writes no loss fence mark (`marks_written` of the kernel crate reads false)",
        ),
        (
            "missing-reports",
            "this service has no source of host reports",
        ),
        (
            "missing-words",
            "this service has no judgment over the words of the zone's hosts: none given",
        ),
        (
            "missing-zone",
            "the assignment of this service's own host does not name this service's zone",
        ),
    ];
    for (scenario, premise) in rows {
        let ran = ran(scenario);
        assert_eq!(ran.code, Some(0), "{scenario}: {:#?}", ran.lines);
        assert_eq!(
            ran.opening(PLANS),
            [format!("{PLANS}{premise}")],
            "{scenario}"
        );
        assert!(
            ran.opening("act: lab_acts is set and this start's premises hold")
                .is_empty()
        );
        // The first round that would act ends with the line of a round that is not carried out, which names
        // the missing premise.
        let held = ran.opening(HELD);
        assert_eq!(held.len(), 1, "{scenario}: {:#?}", ran.lines);
        assert!(
            held[0].starts_with(&format!("{HELD}{premise}; at_us=")),
            "{scenario}: {held:?}"
        );
        assert_eq!(ran.record["rounds"], json!(45), "{scenario}");
        assert!(ran.wrote_and_asked_nothing(), "{scenario}: {}", ran.record);
        assert!(ran.steps().is_empty(), "{scenario}: {:#?}", ran.lines);
    }
}

/// The program's own start over a configuration that holds the setting: its build writes no fence mark, it
/// installs no report source and it has no judgment over the zone's words, so it names all three at once, and
/// the cause for which this host's assignment gave no qualification, and plans.
#[test]
fn the_program_s_own_start_names_every_premise_its_build_lacks_and_plans() {
    let ran = ran("real-start");
    assert_eq!(ran.code, Some(0), "{:#?}", ran.lines);
    let premises = [
        "this build writes no loss fence mark (`marks_written` of the kernel crate reads false)",
        "this service has no source of host reports",
        "this service has no judgment over the words of the zone's hosts: none given",
        "the assignment of this service's own host does not name this service's zone",
    ];
    assert_eq!(
        ran.opening(PLANS),
        premises.map(|premise| format!("{PLANS}{premise}"))
    );
    // The program's first round ends with the line that names the missing mark, and no later round repeats it.
    let held = ran.opening(HELD);
    assert_eq!(held.len(), 1, "{:#?}", ran.lines);
    assert!(
        held[0].starts_with(&format!("{HELD}{}; at_us=", premises[0])),
        "{held:?}"
    );
    let cause = "act: the assignment of this service's own host gave no qualification: ";
    assert_eq!(ran.opening(cause).len(), 1, "{:#?}", ran.lines);
    assert!(ran.wrote_and_asked_nothing(), "{}", ran.record);
}

/// A word that does not hold keeps the service a planner, from the start and from a new directory file on, and
/// the line names the host's number and the cause. A service that judged the words at its start alone acts
/// behind the second directory file and fails the second row.
#[test]
fn a_host_s_word_that_does_not_hold_keeps_the_service_a_planner_at_the_start_and_at_a_new_directory_file()
 {
    for (scenario, version) in [("word-fails", 1), ("new-directory", 2)] {
        let ran = ran(scenario);
        assert_eq!(ran.code, Some(0), "{scenario}: {:#?}", ran.lines);
        assert_eq!(ran.opening(ACTS), [ACTS], "{scenario}");
        let failed = format!(
            "act: host 5's word for the zone does not hold: its word names zone zz-fixture-1b; the service \
             plans until a directory file whose every host's word holds (directory version {version})"
        );
        assert_eq!(
            ran.opening("act: host "),
            [failed],
            "{scenario}: {:#?}",
            ran.lines
        );
        let held = ran.opening(HELD);
        assert_eq!(held.len(), 1, "{scenario}: {:#?}", ran.lines);
        assert!(held[0].starts_with(&format!("{HELD}the word of host 5 does not hold; at_us=")));
        // Behind the word that failed no round writes the zone's record or asks the provider.
        let puts = ran
            .holds()
            .iter()
            .filter(|met| met.starts_with("put"))
            .count();
        assert_eq!(puts, [0, 2][version - 1], "{scenario}: {:?}", ran.holds());
        assert!(
            ran.asked_nothing() && ran.wrote_its_hold_alone(),
            "{scenario}: {}",
            ran.record
        );
        assert!(ran.steps().is_empty(), "{scenario}: {:#?}", ran.lines);
    }
}

/// A round whose plan holds a volume that no word names is not carried out, whole, and the line names the
/// volume and its shard; so is a round whose plan holds a step of a shard that the service's own host owns.
#[test]
fn a_round_is_held_whole_over_an_unnamed_volume_and_on_the_owner_s_own_host() {
    let rows = [
        (
            "unnamed-volume",
            "no host's word names volume vol-a1 of shard 1",
        ),
        (
            "on-owner",
            "this service runs on host 2, which owns shard 1, and a loop acts for a shard from a standby's host alone",
        ),
    ];
    for (scenario, cause) in rows {
        let ran = ran(scenario);
        assert_eq!(ran.code, Some(0), "{scenario}: {:#?}", ran.lines);
        assert_eq!(ran.opening(ACTS), [ACTS], "{scenario}");
        let held = ran.opening(HELD);
        assert_eq!(held.len(), 1, "{scenario}: {:#?}", ran.lines);
        assert!(
            held[0].starts_with(&format!("{HELD}{cause}; at_us=")),
            "{scenario}: {held:?}"
        );
        // The rounds ahead of the loss hold an empty plan and act; from the held round on nothing is written.
        let puts = ran
            .holds()
            .iter()
            .filter(|met| met.starts_with("put"))
            .count();
        assert_eq!(puts, 4, "{scenario}: {:?}", ran.holds());
        assert!(
            ran.asked_nothing() && ran.wrote_its_hold_alone(),
            "{scenario}: {}",
            ran.record
        );
        assert!(ran.steps().is_empty(), "{scenario}: {:#?}", ran.lines);
    }
}

/// An owner host that falls silent while the provider lists it running, beside a standby that reports no
/// refused takeover, keeps its attachment: the service that acts ends nothing, asks for no detach and prints no
/// owner as lost. A service that took silence for a loss fails here.
#[test]
fn a_silent_owner_that_the_provider_lists_running_beside_no_refused_takeover_is_left_attached() {
    let ran = ran("silent-running");
    assert_eq!(ran.code, Some(0), "{:#?}", ran.lines);
    assert_eq!(ran.opening(ACTS), [ACTS]);
    assert_eq!(ran.record["rounds"], json!(45));
    assert!(
        ran.opening("act: owner host").is_empty(),
        "{:#?}",
        ran.lines
    );
    assert!(
        ran.asked_nothing() && ran.wrote_its_hold_alone(),
        "{}",
        ran.record
    );
    assert!(ran.steps().is_empty(), "{:#?}", ran.lines);
    let ended = "act: the service ends with no call of it open at the provider: it sent no attach and no detach";
    assert_eq!(ran.lines.last().map(String::as_str), Some(ended));
}

/// A list of the provider that shows the detached instance once, behind the first settled list, starts the
/// mark's pair of lists anew: the mark follows that wrong list by a settle time or more, and it is written. A
/// service that marked on two lists a settle time apart with a sighting between them fails here.
#[test]
fn a_list_that_is_wrong_once_delays_the_mark_until_two_settled_lists_follow_it() {
    let ran = ran("wrong-once");
    assert_eq!(ran.code, Some(0), "{:#?}", ran.lines);
    assert!(
        ran.record["wrong_reads"].as_u64().unwrap() >= 1,
        "{}",
        ran.record
    );
    assert_eq!(ran.record["marked"], json!(true), "{:#?}", ran.lines);
    let wrong_us = ran.record["detached_us"].as_u64().unwrap() + SETTLE_US + 10 * TICK_US;
    let steps = ran.steps();
    let (last, mark_us) = steps.last().unwrap();
    assert_eq!(*last, MARK, "{:#?}", ran.lines);
    // A line's `at_us` counts from the loop's origin, and the record's instants are the clock's own.
    let mark_us = START_US + mark_us;
    assert!(
        mark_us >= wrong_us + SETTLE_US,
        "{wrong_us} {mark_us} {:#?}",
        ran.lines
    );
    assert!(ran.shard_stands());
}

/// Lists that keep showing the detached instance take nothing: no mark is written, the shard record's value
/// stands, the fence alarms at its bound, and each further detach follows the one before it by the settle time
/// or more.
#[test]
fn lists_that_stay_wrong_take_nothing_and_the_fence_alarms() {
    let ran = ran("wrong-always");
    assert_eq!(ran.code, Some(0), "{:#?}", ran.lines);
    assert_eq!(ran.record["rounds"], json!(160));
    assert!(
        ran.record["wrong_reads"].as_u64().unwrap() >= 1,
        "{}",
        ran.record
    );
    assert_eq!(ran.record["marked"], json!(false), "{:#?}", ran.lines);
    assert!(ran.shard_stands());
    let steps = ran.steps();
    assert!(
        steps.iter().all(|(answer, _)| *answer != MARK),
        "{:#?}",
        ran.lines
    );
    let alarmed = |(answer, _): &(&str, u64)| answer.contains("answer=Alarm(Fence)");
    assert!(steps.iter().any(alarmed), "{:#?}", ran.lines);
    let detaches = ran.calls("DetachVolume");
    assert!(detaches.len() >= 2, "{detaches:?}");
    let spaced = |pair: &[u64]| pair[1] >= pair[0] + SETTLE_US;
    assert!(detaches.windows(2).all(spaced), "{detaches:?}");
}

/// A detach that gets no answer is unknown: the step says so, the loop lists the volume again before it asks
/// again, a settle time or more behind the first request, and the road ends at the mark. A service that asked
/// again in the next round, or that took the unanswered request as sent and waited for two lists that never
/// come clean, fails here.
#[test]
fn an_unanswered_detach_is_asked_again_behind_a_list_and_the_settle_time() {
    let ran = ran("unanswered-detach");
    assert_eq!(ran.code, Some(0), "{:#?}", ran.lines);
    let unknown = "Detach shard=1 host=2 volume=vol-a1 answer=Wait(Unknown) reclaim=DetachUnknown";
    let steps = ran.steps();
    assert!(
        steps.iter().any(|(answer, _)| *answer == unknown),
        "{:#?}",
        ran.lines
    );
    let detaches = ran.calls("DetachVolume");
    assert_eq!(detaches.len(), 2, "{detaches:?}");
    assert!(detaches[1] >= detaches[0] + SETTLE_US, "{detaches:?}");
    let between = |at: &u64| detaches[0] < *at && *at < detaches[1];
    assert!(ran.calls("DescribeVolumes vol-a1").iter().any(between));
    assert_eq!(ran.record["marked"], json!(true), "{:#?}", ran.lines);
    assert_eq!(steps.last().unwrap().0, MARK, "{:#?}", ran.lines);
}

/// A lab build's load takes the setting with its two absolute paths, and refuses a path that is not absolute.
#[test]
fn a_lab_build_loads_the_setting_with_two_absolute_paths() {
    let scratch = Scratch::new("acts-setting");
    let config = configured(&scratch, "setting");
    let service = config::load(&config).unwrap();
    let files = service.lab_acts().unwrap();
    assert_eq!(files.assignment, scratch.path().join("assignment"));
    assert_eq!(files.host_key, scratch.path().join("host.key"));
    let relative = scratch.config(|config| {
        config["lab_acts"] = json!({ "assignment": "assignment", "host_key": "/host.key" });
    });
    let refused = config::load(&relative).err().map(|error| error.to_string());
    assert_eq!(
        refused.as_deref(),
        Some("configuration field \"lab_acts\": invalid value")
    );
}

/// Whether `answers` holds `wanted` in that order, with any others between them.
fn in_order(answers: &[&str], wanted: &[&str]) -> bool {
    let mut rest = answers.iter();
    wanted.iter().all(|step| rest.any(|answer| answer == step))
}

/// A shard whose volume is lost stands at the alarm of the create this service does not make: its step ends
/// at the loop's alarm of a refused layout, nothing is written for a create, and one line says that this
/// service creates no volume. The road of the lost owner of the other shard needs no create and goes to its
/// mark. A service that answered the create `Failed` writes a receipt and fails here, and so does one whose
/// alarmed shard held the other's steps.
#[test]
fn a_shard_at_the_refused_create_s_alarm_holds_no_lost_owner_s_road() {
    let ran = ran("create-refused");
    assert_eq!(ran.code, Some(0), "{:#?}", ran.lines);
    let steps = ran.steps();
    let answers: Vec<&str> = steps.iter().map(|(answer, _)| *answer).collect();
    let refused = "Replace shard=2 host=none volume=vol-a2 answer=Alarm(Step(Layout(TooWide { units: 64, max: 0 })))";
    assert!(
        in_order(&answers, &[refused, END, DETACH, MARK]),
        "{:#?}",
        ran.lines
    );
    let said = "act: this service creates no volume: its provider refused 1 layouts in this round, and each step \
                that would create one stays at its alarm";
    assert_eq!(ran.opening("act: this service creates no volume"), [said]);
    assert_eq!(ran.record["marked"], json!(true));
    let writes = ran.record["writes"].as_array().unwrap();
    let of_create =
        |key: &Value| key == "replacement#2" || key == "volume#vol-a2" || key == "shard#2";
    assert!(!writes.iter().any(of_create), "{writes:?}");
}

/// A provider that refuses each attach, as it does for a role with no right to attach, is the attach step's
/// wait: the step answers `AttachRefused` and asks again no sooner than the attach's settle time, and the road
/// of the lost owner of the other shard goes to its mark. A service that took the refusal as an end of its
/// round fails here.
#[test]
fn a_refused_attach_is_its_step_s_wait_and_the_takeover_s_road_goes_on() {
    let ran = ran("attach-refused");
    assert_eq!(ran.code, Some(0), "{:#?}", ran.lines);
    let steps = ran.steps();
    let answers: Vec<&str> = steps.iter().map(|(answer, _)| *answer).collect();
    let refused = "Attach shard=2 host=4 volume=vol-a2 answer=Wait(AttachRefused(Other)) reply=Refused(Other)";
    assert!(
        in_order(&answers, &[END, DETACH, refused, MARK]),
        "{:#?}",
        ran.lines
    );
    let attaches = ran.calls("AttachVolume");
    assert_eq!(ran.calls("AttachVolume vol-a2 i-00000004"), attaches);
    assert!(attaches.len() >= 2, "{attaches:?}");
    assert!(
        attaches.windows(2).all(|pair| pair[1] >= pair[0] + 30 * S),
        "{attaches:?}"
    );
    assert_eq!(ran.record["marked"], json!(true));
}

/// A round is held whole where the directory lists a disk and where a listed shard has no record: the service
/// acts for shards of shared reach alone, an absent record states none, and the line names the first cause.
/// Neither round writes the zone's record. A service that read the plan's own shards alone acts beside the
/// second shard and fails the second row.
#[test]
fn a_round_is_held_whole_over_a_listed_disk_and_over_a_shard_with_no_record() {
    let rows = [
        (
            "disk-listed",
            "the directory lists a disk, vol-0000000d of host 6, and this service acts for shards of shared reach \
             alone",
        ),
        (
            "absent-record",
            "shard 2 has no record, and an absent record states no shared reach",
        ),
    ];
    for (scenario, cause) in rows {
        let ran = ran(scenario);
        assert_eq!(ran.code, Some(0), "{scenario}: {:#?}", ran.lines);
        assert_eq!(ran.opening(ACTS), [ACTS], "{scenario}");
        let held = ran.opening(HELD);
        assert_eq!(held.len(), 1, "{scenario}: {:#?}", ran.lines);
        assert!(
            held[0].starts_with(&format!("{HELD}{cause}; at_us=")),
            "{scenario}: {held:?}"
        );
        assert!(ran.wrote_and_asked_nothing(), "{scenario}: {}", ran.record);
        assert!(ran.steps().is_empty(), "{scenario}: {:#?}", ran.lines);
    }
}

/// NO-LOSS-FENCE: a round is held whole where a listed shard holds a receipt that has not ended, one of a later
/// generation than the shard's record, at any phase and under a hold or not: the line names the shard and the
/// phase, no round writes the zone's record, and the lost owner of the other shard is not ended. A service that
/// held the receipt's own shard alone ends shard 1's owner and fails both rows; one that read a hold as an end
/// fails the second.
#[test]
fn a_round_is_held_whole_beside_a_receipt_that_has_not_ended_with_or_without_a_hold() {
    let rows = [
        ("receipt-pending", "Open"),
        ("receipt-held", "Issued, under a hold"),
    ];
    for (scenario, phase) in rows {
        let ran = ran(scenario);
        assert_eq!(ran.code, Some(0), "{scenario}: {:#?}", ran.lines);
        assert_eq!(ran.opening(ACTS), [ACTS], "{scenario}");
        let cause = format!(
            "{HELD}shard 2 holds a receipt that has not ended, at phase {phase}, and this service carries \
             nothing out beside a replacement; at_us="
        );
        let held = ran.opening(HELD);
        assert_eq!(held.len(), 1, "{scenario}: {:#?}", ran.lines);
        assert!(held[0].starts_with(&cause), "{scenario}: {held:?}");
        assert!(ran.wrote_and_asked_nothing(), "{scenario}: {}", ran.record);
        assert!(ran.steps().is_empty(), "{scenario}: {:#?}", ran.lines);
        assert!(
            ran.opening("act: this service turned down the detach")
                .is_empty(),
            "{scenario}: {:#?}",
            ran.lines
        );
    }
}

const AWAY: &str = "host 6's loop holds zone 1 by the record acting#1, so this loop carries nothing out until its \
                    next start, and a start takes the zone over only in its first round and only by \
                    `takes_over` of `lab_acts` naming host 6";

/// Two loops that start at one instant: the other's create of the zone's record lands between this loop's
/// read and its own create, which loses its condition. This loop names the holder, sends the provider no call
/// through the owner's loss and reads the record no more.
#[test]
fn of_two_loops_that_start_at_one_instant_the_one_whose_create_loses_is_turned_away() {
    let ran = ran("claim-race");
    assert_eq!(ran.code, Some(0), "{:#?}", ran.lines);
    assert_eq!(ran.holds(), ["get absent", "put lost", "get v1"]);
    let lost = "act: another loop wrote the record of the zone's acting loop ahead of this round's write, which \
                lost its condition";
    assert_eq!(ran.opening(lost), [lost]);
    let held = ran.opening(HELD);
    assert_eq!(held.len(), 1, "{:#?}", ran.lines);
    assert!(
        held[0].starts_with(&format!("{HELD}{AWAY}; at_us=")),
        "{held:?}"
    );
    assert!(
        ran.asked_nothing() && ran.wrote_its_hold_alone(),
        "{}",
        ran.record
    );
    assert!(ran.steps().is_empty(), "{:#?}", ran.lines);
    assert_eq!(ran.holder(), (6, 1));
}

/// A loop whose record another loop took between two rounds sends no call in the second: the round that ended
/// the owner's attach entry stands, the detach of the next round is never asked for, and the loop names the
/// holder.
#[test]
fn a_loop_whose_record_another_took_between_two_rounds_sends_no_call_in_the_second() {
    let ran = ran("taken-between");
    assert_eq!(ran.code, Some(0), "{:#?}", ran.lines);
    let answers: Vec<&str> = ran.steps().iter().map(|(answer, _)| *answer).collect();
    assert_eq!(answers, [END], "{:#?}", ran.lines);
    assert!(ran.asked_nothing(), "{}", ran.record["calls"]);
    let held = ran.opening(HELD);
    assert_eq!(held.len(), 1, "{:#?}", ran.lines);
    assert!(
        held[0].starts_with(&format!("{HELD}{AWAY}; at_us=")),
        "{held:?}"
    );
    let holds = ran.holds();
    assert_eq!(
        holds[holds.len() - 2..],
        ["put lost", "get v6"],
        "{holds:?}"
    );
    assert_eq!(ran.holder(), (6, 6));
}

/// The same host's next start goes on by itself over the record its earlier run left, and a start over another
/// host's record takes the zone over only where the configuration's word names that very host and only in its
/// first round: a word that names another host, and the matching word behind rounds that were held, take
/// nothing over and write nothing.
#[test]
fn a_start_goes_on_over_its_own_record_and_takes_another_s_over_by_the_matching_word_alone() {
    let same = ran("same-host");
    assert_eq!(same.holds()[..2], ["get v7", "put v8"], "{:#?}", same.lines);
    assert_eq!(same.record["marked"], json!(true), "{:#?}", same.lines);
    assert!(same.opening("act: this loop of host").is_empty());

    let wrong = ran("wrong-word");
    assert_eq!(wrong.holds(), ["get v3"], "{:#?}", wrong.lines);
    let held = wrong.opening(HELD);
    assert_eq!(held.len(), 1, "{:#?}", wrong.lines);
    assert!(
        held[0].starts_with(&format!("{HELD}{AWAY}; at_us=")),
        "{held:?}"
    );
    assert!(wrong.wrote_and_asked_nothing(), "{}", wrong.record);
    assert_eq!(wrong.holder(), (6, 3));

    let right = ran("right-word");
    assert_eq!(
        right.holds()[..2],
        ["get v3", "put v4"],
        "{:#?}",
        right.lines
    );
    let took = "act: this loop of host 1 took the zone over from host 6 by the configuration's word, in the \
                first round of its start, and carries its first step out behind that start's warm-up";
    assert_eq!(right.opening(took), [took]);
    assert_eq!(right.record["marked"], json!(true), "{:#?}", right.lines);
    assert_eq!(right.holder().0, STANDBY);

    // The matching word in a start whose first rounds were held, here by a host's word that held only from
    // the second directory file on, takes nothing over: the loop reads the record in a later round than its
    // first, is turned away and writes nothing. A holder that let the word take over at its first reading of
    // the record, whichever round made it, writes here, past the warm-up of its start.
    let late = ran("late-word");
    assert_eq!(late.holds(), ["get v3"], "{:#?}", late.lines);
    let held = late.opening(HELD);
    assert_eq!(held.len(), 2, "{:#?}", late.lines);
    assert!(held[0].starts_with(&format!("{HELD}the word of host 5 does not hold; at_us=")));
    assert!(
        held[1].starts_with(&format!("{HELD}{AWAY}; at_us=")),
        "{held:?}"
    );
    assert!(late.wrote_and_asked_nothing(), "{}", late.record);
    assert_eq!(late.holder(), (6, 3));
}

/// A write of the zone's record whose reply does not come ends its round with nothing carried out, whether it
/// landed or not, and the next round reads the record first and goes on: the end of the owner's attach entry,
/// which the silent round would have made, comes one round later, and the road ends at the mark.
#[test]
fn an_unanswered_write_of_the_zone_s_record_ends_its_round_and_the_next_round_reads_first() {
    for (scenario, met) in [("unknown-landed", "get v5"), ("unknown-unlanded", "get v4")] {
        let ran = ran(scenario);
        assert_eq!(ran.code, Some(0), "{scenario}: {:#?}", ran.lines);
        let holds = ran.holds();
        let silent = holds
            .iter()
            .position(|hold| *hold == "put unanswered")
            .unwrap();
        assert_eq!(holds[silent + 1], met, "{scenario}: {holds:?}");
        assert!(
            holds[silent + 2].starts_with("put v"),
            "{scenario}: {holds:?}"
        );
        let held = ran.opening(HELD);
        let cause = format!(
            "{HELD}this round's write of the record of the zone's acting loop got no acknowledgement \
             (Transport), and the next round reads the record first; at_us="
        );
        assert_eq!(held.len(), 1, "{scenario}: {:#?}", ran.lines);
        assert!(held[0].starts_with(&cause), "{scenario}: {held:?}");
        let steps = ran.steps();
        assert_eq!(steps[0].0, END, "{scenario}: {:#?}", ran.lines);
        assert!(steps[0].1 >= 5 * TICK_US, "{scenario}: {:#?}", ran.lines);
        assert_eq!(
            ran.record["marked"],
            json!(true),
            "{scenario}: {:#?}",
            ran.lines
        );
    }
}
