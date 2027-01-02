//! Replays the binder model's traces against two binder processes that
//! share one fixture tree, and compares the model's state after every
//! action with what the processes and the tree show.
//!
//! Each bind and release of a trace runs [`Binder`] in a fresh child of the
//! test executable, connected to this supervisor through
//! [`replay_control`]. The child stops before and after every step of the
//! model, so the supervisor runs one action at a time: it requires the
//! child's next step to be the trace's next action of that binder, on the
//! action's device, lets the step run or refuses it as the action's input
//! says, and reads the result. A bind and a release take a device lock at
//! one step of the child, so the supervisor holds the action's name to the
//! call that the child runs. `crash` sends `SIGKILL` to a child stopped
//! after a step, or before a step that the supervisor read ahead, and
//! confirms the signal; a later action of that binder
//! starts a fresh process. A bind whose binder's record on disk is of an
//! earlier boot runs [`Binder::bind_earlier`], which reads that record at a
//! step of its own inside the model's first checks; every other bind runs
//! [`Binder::bind`]. The clear of an earlier record judges its devices behind
//! its consultation with no step between them, so behind that step the
//! supervisor lets the child go on to the end of its call or to its next
//! step, the record's removal, and refuses every other report.
//!
//! A binder's process takes each action but `reboot`, `depart` and `crash`,
//! which the supervisor does.
//! `reboot` and `depart` are the supervisor's own acts on the fixture tree.
//! A reboot kills every child, names the next boot and lays a new function
//! at each address on its kernel driver, with the ENI's network as a boot
//! brings it up. A departure lays a new function at its one address. The
//! device that a new function carries is the one that stood at the address,
//! or the other of the address's two where the action exchanges it: the
//! controller of another volume, or the interface of another ENI.
//!
//! Compared after every action, `init` included: both owners' lock holders
//! and each device lock's holder, read from the lock lines of each child's
//! `/proc/<pid>/fdinfo`; each open group guard, by the descriptor the child
//! reports, checked in `/proc/<pid>/fd`; each owner's record, as its file's
//! presence, the devices its raw lines name and the devices
//! [`Mappings::read`] gives, whether its boot is another than the tree's,
//! and the device it names at each address; every device's driver and
//! override in the fixture's sysfs; the device that stands at each address,
//! by the controller's serial and the MAC of the interface on the ENI's
//! function; the ENI's network
//! state; until a call ends, whether its bind passed its first checks over
//! the binder's record, the devices its bind wrote an override for and the
//! devices its release wrote, from the child's journal of kernel writes,
//! against the devices the release's record named, and the count, modulo
//! four, of network commands its restore has run; and the outcome the action
//! reported, empty for an action that reports none.
//! The model's step counter and request sets are its own bookkeeping; the
//! order of the children's steps stands for them. Any other field of the
//! model's state that the replay does not observe fails the run.
//!
//! A release's result and a refused clear's are read whole, against the
//! typed result that the record and the tree give: the devices a release
//! passed, the boot that a cleared record held, and the device and the
//! driver that a refused clear names. The refusals of a lock, of a
//! consultation, of a group guard and of the first checks, and a rollback's
//! result, are read by their first words.
//!
//! After every action the census also holds: each device on `vfio-pci` is
//! named by exactly one owner's readable record.
//!
//! The committed traces replay under plain `cargo test`. Each records its
//! recipe and the digest of `quint/binder.qnt` under `#meta.binder`, written
//! by `bash scripts/tool.sh binder_fixtures --quint quint --output DIR`; the
//! `quint` lane regenerates them, requires the committed files to equal them
//! and replays them.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::{MetadataExt, symlink};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::attachment_change_tests::{OTHER_ENI, OTHER_MAC, V2};
use super::binder::{
    BindError, BindRequest, Binder, EarlierBoot, EniRequest, Left, Released, VFIO, mappings_path,
};
use super::binder_tests::{ALLOWLISTED, PEERS};
use super::cut_tests::handed;
use super::fake_links::{self, Link};
use super::fixture::{
    BDF, ENI, ENI_BDF, ENI_MAC, ENI_NETDEV, FakeKernel, FakeMetadata, Fixture, Journal, Live,
    VOLUME, host_at, neighbor_entry, owner_dir, status_quiet, temp_base, tools, with_non_utf8_base,
};
use super::host_change::{self, Carried};
use super::kind::DeviceRequest;
use super::lock::LOCK_NAME;
use super::mappings::Mappings;
use super::replay_control::{self, Command, ROLLED_BACK, Report};
use crate::exact_child::{self, ExactChild, Outcome};

/// The child test's own ID, which the supervisor runs by exact name.
const CHILD: &str = "bind::replay_tests::the_supervised_binder_child_runs_its_call";

/// The environment the supervisor hands each child.
const ROOT: &str = "KESTRIKE_BIND_REPLAY_ROOT";
const OWNER: &str = "KESTRIKE_BIND_REPLAY_OWNER";
const MODE: &str = "KESTRIKE_BIND_REPLAY_MODE";
const REQUEST: &str = "KESTRIKE_BIND_REPLAY_REQUEST";
const STANDING: &str = "KESTRIKE_BIND_REPLAY_STANDING";
const SOCKET: &str = "KESTRIKE_BIND_REPLAY_SOCKET";
const JOURNAL: &str = "KESTRIKE_BIND_REPLAY_JOURNAL";

/// The wait for one report of a child. A child reaches its next step in
/// under one second in an unoptimized build on a development host.
const DEADLINE: Duration = Duration::from_secs(30);

/// The model's devices: 0 is the controller and 1 the ENI.
const DEVICES: [&str; 2] = [BDF, ENI_BDF];
const KERNEL_DRIVERS: [&str; 2] = ["nvme", "ena"];
/// The PCI vendor and device that the fixture gives each device's function.
const PCI: [(u16, u16); 2] = [(0x1d0f, 0x8061), (0x1d0f, 0xec20)];
/// The two devices that can stand at each address, in the model's numbering:
/// the controller of either volume, and either ENI with its MAC.
const VOLUMES: [&str; 2] = [VOLUME, V2];
const ENIS: [(&str, &str); 2] = [(ENI, ENI_MAC), (OTHER_ENI, OTHER_MAC)];
/// The ENI's next hops and the MACs they resolve to.
const HOPS: [(&str, &str); 2] = [
    ("10.0.1.9", "0a:00:00:00:01:09"),
    ("10.0.1.1", "0a:00:00:00:01:01"),
];

/// The commands a restore of the ENI's network state runs, in order.
const NETWORK_COMMANDS: [&str; 4] = [
    "ip link set dev if6 mtu 9001",
    "ip link set dev if6 up",
    "ip addr replace 10.0.1.5/24 brd 10.0.1.255 metric 1003 dev if6",
    "ip route replace 10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 dev if6",
];
const ADDRESSES: &str = "10.0.1.5/24 brd 10.0.1.255 metric 1003";
const ROUTES: &str = "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003";

const MODEL: &[u8] = include_bytes!("../../../../quint/binder.qnt");
const CAMPAIGN: &str = include_str!("replay_fixtures/campaign.itf.json");
const LOCK_GAP_PREFIX: &str = include_str!("replay_fixtures/lock_gap_prefix.itf.json");
const BOOT_CHANGE: &str = include_str!("replay_fixtures/boot_change.itf.json");
/// Each committed trace by its name, with the count of its actions.
const FIXTURES: [(&str, &str, usize); 3] = [
    ("campaign", CAMPAIGN, 225),
    ("lock_gap_prefix", LOCK_GAP_PREFIX, 7),
    ("boot_change", BOOT_CHANGE, 62),
];

/// The campaign's kills, each confirmed as a `SIGKILL` death.
const CAMPAIGN_DEATHS: usize = 6;
/// The actions and the outcomes of a boot's change, the last of each table:
/// the campaign takes none of them, and the trace of a boot's change each.
const BOOT: usize = 3;
/// Every action of the model, in the model's order. Each runs in one of the
/// traces, and no one trace runs them all.
const ACTIONS: [&str; 34] = [
    "bindOwner",
    "bindPreflight",
    "bindDeviceLock",
    "consultRecords",
    "resolveHops",
    "publish",
    "secondCapture",
    "setOverride",
    "unbind",
    "vfioBind",
    "bindReturn",
    "crash",
    "liveOwnerRefusal",
    "releaseOwner",
    "readRecord",
    "releaseDeviceLock",
    "releaseConsult",
    "groupGuard",
    "restoreUnbind",
    "restoreOverride",
    "restoreBind",
    "restoreOriginalOverride",
    "networkBatch",
    "unlink",
    "releaseReturn",
    "rollbackUnbind",
    "rollbackOverride",
    "rollbackBind",
    "rollbackOriginalOverride",
    "rollbackNetworkBatch",
    "rollbackReturn",
    "republish",
    "reboot",
    "depart",
];
/// Every outcome of the model but `guard-refused`. Each is reached in one of
/// the traces, and no one trace reaches them all.
const OUTCOMES: [&str; 16] = [
    "preflight-refused",
    "contention-refused",
    "other-owner-refused",
    "published",
    "second-capture-refused",
    "driver-refused",
    "bound",
    "crash-before-publish",
    "crash-after-publish",
    "fresh-release-refuses-missing",
    "fresh-release-restores",
    "rolled-back",
    "live-owner-refused",
    "clear-refused",
    "earlier-cleared",
    "left-passed",
];

/// The instance metadata of a host whose dataplane ENI is `id` with the
/// MAC `mac`.
fn metadata_of((id, mac): (&str, &str)) -> FakeMetadata {
    let metadata = FakeMetadata::new();
    let mut paths = metadata.0.lock().unwrap();
    let renamed = paths.drain().map(|(path, value)| {
        let value = match path.ends_with("/interface-id") && value == ENI {
            true => id.to_owned(),
            false => value.replace(ENI_MAC, mac),
        };
        (path.replace(ENI_MAC, mac), value)
    });
    *paths = renamed.collect();
    drop(paths);
    metadata
}

/// Runs the bind or release its environment names against the supervisor's
/// fixture tree, stopping at every step, and reports the call's result. A
/// bind requests the device that stands at each address it names. Outside
/// a child it does nothing.
#[test]
fn the_supervised_binder_child_runs_its_call() {
    if !exact_child::is_child(CHILD) {
        return;
    }
    exact_child::report(&exact_child::entered(CHILD));
    let env = |key: &str| std::env::var(key).unwrap_or_else(|_| panic!("{key} is set"));
    let root = handed(ROOT);
    let owner: usize = env(OWNER).parse().unwrap();
    let call = env(MODE);
    // A bind over the binder's earlier record makes the driver writes of a
    // bind.
    let mode = match call.as_str() {
        "bindEarlier" => "bind",
        call => call,
    };
    let numbers = |key: &str| -> Vec<usize> {
        let listed = env(key);
        let listed = listed.split(',').filter(|number| !number.is_empty());
        listed.map(|number| number.parse().unwrap()).collect()
    };
    let (requested, standing) = (numbers(REQUEST), numbers(STANDING));
    replay_control::connect(root.clone(), &handed(SOCKET), mode);
    let host = host_at(&root);
    let kernel = FakeKernel::new(&host);
    // The address listing of the ENI's device shows the MAC of the ENI that
    // stands at its address.
    let link = Link::ether(6, ENI_NETDEV, ENIS[standing[1]].1);
    fake_links::script_addresses(&kernel, &link, &[fake_links::ens6_address()]);
    let state_dir = root.join(format!("owner-{owner}"));
    kernel.journal.replace(Some(Journal {
        log: OpenOptions::new()
            .create(true)
            .append(true)
            .open(handed(JOURNAL))
            .unwrap(),
        record: mappings_path(&state_dir),
    }));
    for (hop, mac) in HOPS {
        kernel
            .answers
            .borrow_mut()
            .insert(hop.parse().unwrap(), mac);
    }
    let binder = Binder {
        host,
        kernel,
        state_dir,
    };
    let others = [root.join(format!("owner-{}", 1 - owner))];
    let result = match call.as_str() {
        "bind" | "bindEarlier" => {
            let manifest = Fixture::manifest_of(&binder.host);
            let (volume, eni) = (VOLUMES[standing[0]], ENIS[standing[1]]);
            let metadata = metadata_of(eni);
            let request = BindRequest {
                device: requested.contains(&0).then_some(DeviceRequest::ebs(volume)),
                eni: requested.contains(&1).then_some(EniRequest {
                    id: eni.0,
                    peers: &PEERS,
                    metadata: &metadata,
                }),
                posture: ALLOWLISTED,
                wc: &manifest,
                others: &others,
            };
            match call.as_str() {
                "bind" => binder.bind(&request).map(|_| None),
                _ => binder.bind_earlier(&request).0.map(|_| None),
            }
        }
        "release" => binder.release_kept(&others).0.map(Some),
        _ => panic!("unknown mode {call}"),
    };
    // A call that returns after its last step stops once more, so the
    // supervisor can kill it before it exits.
    let rolled_back = replay_control::mode() == "rollback";
    if result.is_ok() || rolled_back {
        let phase = match (rolled_back, mode) {
            (true, _) => "rollbackReturn",
            (false, "bind") => "bindReturn",
            _ => "releaseReturn",
        };
        replay_control::before(phase, "");
        replay_control::after(phase, "", true);
    }
    replay_control::returned(&format!("{result:?}"));
}

/// One supervised child: its connection, whether it waits for `advance`,
/// the report of a next step it already waits to run, the call it runs, its
/// journal of kernel writes and the group guards its last report named.
struct Process {
    child: ExactChild,
    stream: BufReader<UnixStream>,
    stopped: bool,
    ahead: Option<Report>,
    mode: &'static str,
    journal: PathBuf,
    guards: BTreeMap<String, (i32, u64, u64)>,
}

impl Process {
    fn report(&mut self) -> Result<Report, String> {
        let mut line = String::new();
        match self.stream.read_line(&mut line) {
            Ok(read) if read > 0 => serde_json::from_str(&line).map_err(|error| error.to_string()),
            Ok(_) => Err("the child closed its connection".into()),
            Err(error) => Err(format!("no report from the child: {error}")),
        }
    }

    fn send(&mut self, verb: &str, accept: bool) -> Result<(), String> {
        let command = Command {
            verb: verb.to_owned(),
            accept,
        };
        let mut line = serde_json::to_string(&command).unwrap();
        line.push('\n');
        self.stream
            .get_mut()
            .write_all(line.as_bytes())
            .map_err(|error| format!("the child takes no {verb}: {error}"))
    }

    fn advance(&mut self) -> Result<(), String> {
        if std::mem::take(&mut self.stopped) {
            self.send("advance", true)?;
        }
        Ok(())
    }
}

/// What a replay ran: its actions, the outcomes it reached and the kills
/// it confirmed.
#[derive(Default)]
struct Tally {
    actions: BTreeSet<String>,
    outcomes: BTreeSet<String>,
    deaths: usize,
}

/// The supervisor of one trace: the fixture tree, each binder's live
/// child, what the children's steps and journals have shown, the result
/// each release is due by the record it read, and the count of its reboots
/// and of the functions it laid.
struct Replay {
    processes: [Option<Process>; 2],
    fixture: Fixture,
    requests: [Vec<usize>; 2],
    moved: [BTreeSet<usize>; 2],
    released_names: [BTreeSet<usize>; 2],
    release_writes: BTreeSet<(usize, usize)>,
    network_part: [usize; 2],
    over: [bool; 2],
    due: [Option<Released>; 2],
    outcome: String,
    spawned: usize,
    boots: usize,
    laid: u64,
    tally: Tally,
}

/// One action of a trace, as its state's `last` records it. A reboot and a
/// departure name no binder. The model numbers its binders and its devices
/// 0 and 1 and writes -1 where an action names none; any other number is no
/// action of the model.
struct Action {
    act: String,
    binder: Option<usize>,
    device: Option<usize>,
    requested: Vec<usize>,
    accept: bool,
}

impl Action {
    fn of(last: &Value) -> Result<Self, String> {
        let member = |key: &str| match last[key].as_i64() {
            Some(-1) => Ok(None),
            Some(number @ 0..=1) => Ok(Some(number as usize)),
            _ => Err(format!("last.{key}")),
        };
        let requested = last["requested"].as_array().ok_or("last.requested")?;
        Ok(Self {
            act: last["act"].as_str().ok_or("last.act")?.to_owned(),
            binder: member("binder")?,
            device: member("device")?,
            requested: requested
                .iter()
                .map(|device| Some(device.as_u64().filter(|device| *device < 2)? as usize))
                .collect::<Option<_>>()
                .ok_or("last.requested")?,
            accept: last["accept"].as_bool().ok_or("last.accept")?,
        })
    }

    /// The action as its recipe writes it.
    fn recipe(&self) -> String {
        let Self { act, accept, .. } = self;
        let requested: Vec<String> = self.requested.iter().map(usize::to_string).collect();
        let requested = format!("Set({})", requested.join(", "));
        match (act.as_str(), self.binder, self.device) {
            ("reboot", None, None) => format!("reboot({requested})"),
            ("depart", None, Some(device)) => format!("depart({device})"),
            // A binder's action that names no binder is no entry of a recipe.
            (_, None, _) => format!("{act}()"),
            ("bindOwner", Some(binder), _) => format!("bindOwner({binder}, {requested})"),
            ("bindPreflight", Some(binder), _) => format!("bindPreflight({binder}, {accept})"),
            (
                "secondCapture" | "setOverride" | "unbind" | "vfioBind" | "groupGuard",
                Some(binder),
                Some(d),
            ) => {
                format!("{act}({binder}, {d}, {accept})")
            }
            (_, Some(binder), Some(device)) => format!("{act}({binder}, {device})"),
            (_, Some(binder), None) => format!("{act}({binder})"),
        }
    }
}

/// Writes the ENI's assigned address, its route and its two resolved next
/// hops. With the MTU and the link flags that [`Fixture::netdev`] gives a new
/// interface they are the network state a boot brings up.
fn network_up(fixture: &Fixture) {
    let net = fixture.host.sys.join("class/net").join(ENI_NETDEV);
    fs::write(net.join("addresses"), ADDRESSES).unwrap();
    fs::write(net.join("routes"), ROUTES).unwrap();
    let hops = HOPS.map(|(hop, mac)| neighbor_entry(hop, Some(mac), "REACHABLE"));
    fixture.file(&format!("neigh/{ENI_NETDEV}"), &hops.concat());
}

impl Replay {
    fn new() -> Self {
        Self::under(&temp_base())
    }

    /// [`new`](Self::new) with the fixture tree under `base`.
    fn under(base: &Path) -> Self {
        let fixture = Fixture::under(base, 4096).unlisted();
        for owner in 0..2 {
            owner_dir(fixture.root.join(format!("owner-{owner}"))).unwrap();
        }
        network_up(&fixture);
        Self {
            processes: [None, None],
            fixture,
            requests: Default::default(),
            moved: Default::default(),
            released_names: Default::default(),
            release_writes: BTreeSet::new(),
            network_part: [0, 0],
            over: [false, false],
            due: [None, None],
            outcome: String::new(),
            spawned: 0,
            boots: 0,
            laid: 0,
            tally: Tally::default(),
        }
    }

    fn state_dir(&self, owner: usize) -> PathBuf {
        self.fixture.root.join(format!("owner-{owner}"))
    }

    /// Starts `owner`'s child for `mode` and waits for its connection.
    fn start(&mut self, owner: usize, mode: &'static str) -> Result<(), String> {
        let socket = format!("socket-{}", self.spawned + 1);
        self.start_on(owner, mode, Path::new(&socket))
    }

    fn start_on(&mut self, owner: usize, mode: &'static str, socket: &Path) -> Result<(), String> {
        if self.processes[owner].is_some() {
            return Err(format!("binder {owner} still runs its last call"));
        }
        self.spawned += 1;
        let journal = self.fixture.root.join(format!("journal-{}", self.spawned));
        let io = |error: io::Error| error.to_string();
        let tree = File::open(&self.fixture.root).map_err(io)?;
        let listener = UnixListener::bind(replay_control::address(&tree, socket)).map_err(io)?;
        listener.set_nonblocking(true).map_err(io)?;
        let request: Vec<String> = self.requests[owner].iter().map(usize::to_string).collect();
        let standing = format!("{},{}", self.standing(0)?, self.standing(1)?);
        let child = ExactChild::spawn(
            CHILD,
            &[
                (ROOT, self.fixture.root.as_os_str()),
                (OWNER, OsStr::new(&owner.to_string())),
                (MODE, OsStr::new(mode)),
                (REQUEST, OsStr::new(&request.join(","))),
                (STANDING, OsStr::new(&standing)),
                (SOCKET, socket.as_os_str()),
                (JOURNAL, journal.as_os_str()),
            ],
        )
        .map_err(io)?;
        let until = Instant::now() + DEADLINE;
        let stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock && Instant::now() < until =>
                {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(error) => {
                    let outcome = child.finish(Instant::now());
                    return Err(format!(
                        "binder {owner}'s child did not connect: {error}\n{outcome:?}"
                    ));
                }
            }
        };
        stream.set_nonblocking(false).map_err(io)?;
        stream.set_read_timeout(Some(DEADLINE)).map_err(io)?;
        stream.set_write_timeout(Some(DEADLINE)).map_err(io)?;
        self.processes[owner] = Some(Process {
            child,
            stream: BufReader::new(stream),
            stopped: false,
            ahead: None,
            mode,
            journal,
            guards: BTreeMap::new(),
        });
        Ok(())
    }

    /// Runs `owner`'s next step, which must be `phase` on `device`, and
    /// returns whether it succeeded and, when the call returned with it, the
    /// call's result. A refused step outside [`ROLLED_BACK`] ends the call.
    fn operate(
        &mut self,
        owner: usize,
        phase: &str,
        device: Option<usize>,
        accept: bool,
    ) -> Result<(bool, String), String> {
        let part = self.network_part[owner];
        let process = self.processes[owner]
            .as_mut()
            .ok_or(format!("binder {owner} runs no call"))?;
        let ready = match process.ahead.take() {
            Some(ready) => ready,
            None => {
                process.advance()?;
                process.report()?
            }
        };
        if ready.kind != "ready" || ready.phase != phase {
            return Err(format!(
                "binder {owner}'s next step is {ready:?}, not {phase}"
            ));
        }
        if device.is_some_and(|device| ready.device != DEVICES[device]) {
            return Err(format!("{phase} names {}", ready.device));
        }
        if phase.ends_with("etworkBatch") && ready.device != NETWORK_COMMANDS[part] {
            return Err(format!("network command {part} is {}", ready.device));
        }
        process.send("execute", accept)?;
        let done = process.report()?;
        if done.kind != "done" || done.phase != phase {
            return Err(format!("{phase} ended as {done:?}"));
        }
        process.guards = done.guards;
        process.stopped = true;
        let ok = done.result == "ok";
        if ok || ROLLED_BACK.contains(&phase) {
            return Ok((ok, String::new()));
        }
        Ok((false, self.returned(owner)?))
    }

    /// Lets `owner`'s stopped child go on from its last step. Where the
    /// child's call returns, waits for the child to end and returns the
    /// call's result. Where the child reaches a next step, that step must be
    /// `next`: the child waits to run it, the next
    /// [`operate`](Self::operate) takes it, and `ahead` returns `None`. Any
    /// other report is refused here, so a child that is killed or leaves
    /// with a host's reboot behind this call waited before `next`.
    fn ahead(&mut self, owner: usize, next: Option<&str>) -> Result<Option<String>, String> {
        let process = self.processes[owner]
            .as_mut()
            .ok_or(format!("binder {owner} runs no call"))?;
        process.advance()?;
        let report = process.report()?;
        if report.kind != "result" {
            if report.kind != "ready" || Some(report.phase.as_str()) != next {
                return Err(format!("binder {owner}'s call went on to {report:?}"));
            }
            process.ahead = Some(report);
            return Ok(None);
        }
        let process = self.processes[owner].take().unwrap();
        let outcome = process.child.finish(Instant::now() + DEADLINE);
        if !exact_child::credited(CHILD, &outcome) {
            return Err(format!("binder {owner}'s child {outcome:?}"));
        }
        Ok(Some(report.result))
    }

    /// Lets `owner`'s stopped child return from its call, waits for the
    /// child to end and returns the call's result.
    fn returned(&mut self, owner: usize) -> Result<String, String> {
        match self.ahead(owner, None)? {
            Some(result) => Ok(result),
            None => unreachable!("a return names no next step"),
        }
    }

    /// Forgets what `owner`'s ended call showed: whether its bind passed its
    /// first checks over the binder's record, the devices its bind moved,
    /// the names and writes of its release, the result its release was due
    /// and its count, modulo four, of network commands. The model keeps each
    /// for the length of one call.
    fn ended(&mut self, owner: usize) {
        self.over[owner] = false;
        self.due[owner] = None;
        self.moved[owner].clear();
        self.released_names[owner].clear();
        self.release_writes.retain(|(binder, _)| *binder != owner);
        self.network_part[owner] = 0;
    }

    /// Reads `owner`'s journal: the devices its bind wrote a `vfio-pci`
    /// override for, and the devices its release wrote, each of which the
    /// release's record must have named.
    fn read_journal(&mut self, owner: usize) -> Result<(), String> {
        let Some(process) = self.processes[owner].as_ref() else {
            return Ok(());
        };
        let log = fs::read_to_string(&process.journal).unwrap_or_default();
        for write in log.lines().filter_map(|line| line.strip_prefix("write ")) {
            let (write, _record) = write.rsplit_once(' ').ok_or("a journaled write")?;
            let (path, value) = write.split_once('=').ok_or("a journaled write")?;
            let device = DEVICES
                .iter()
                .position(|bdf| path.contains(bdf) || value == *bdf)
                .ok_or(format!("the write {write} names no managed device"))?;
            if process.mode == "release" {
                if !self.released_names[owner].contains(&device) {
                    return Err(format!("the release wrote {write} outside its record"));
                }
                self.release_writes.insert((owner, device));
            } else if path.ends_with("driver_override") && value == VFIO {
                self.moved[owner].insert(device);
            }
        }
        Ok(())
    }

    /// Kills `owner`'s child, confirms the `SIGKILL` and forgets what its
    /// call showed.
    fn kill(&mut self, owner: usize) -> Result<(), String> {
        let process = self.processes[owner].take().ok_or("a call to kill")?;
        let killed = process.child.kill();
        if !matches!(killed, Outcome::Crashed { signal, .. } if signal == libc::SIGKILL) {
            return Err(format!("binder {owner}'s child {killed:?}"));
        }
        self.ended(owner);
        Ok(())
    }

    /// The class name of the controller at the controller's address.
    fn controller(&self) -> Result<String, String> {
        let io = |error: io::Error| error.to_string();
        let mut names = Vec::new();
        for entry in fs::read_dir(self.fixture.host.sys.join("class/nvme")).map_err(io)? {
            let entry = entry.map_err(io)?;
            let function = fs::read_link(entry.path().join("device"));
            if function.is_ok_and(|function| function.ends_with(BDF)) {
                names.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
        match &names[..] {
            [name] => Ok(name.clone()),
            _ => Err(format!("the controllers {names:?} are at {BDF}")),
        }
    }

    /// The device that stands at the address of `device`, 0 or 1 of
    /// [`VOLUMES`] by the serial its controller shows, or of [`ENIS`] by the
    /// MAC that the network device on the function at the ENI's address
    /// shows.
    fn standing(&self, device: usize) -> Result<usize, String> {
        let sys = &self.fixture.host.sys;
        let (shown, known) = match device {
            0 => {
                let controller = sys.join("class/nvme").join(self.controller()?);
                let serials = VOLUMES.map(|volume| volume.replacen('-', "", 1));
                (controller.join("serial"), serials)
            }
            _ => {
                let function = self.fixture.host.netdev_function(ENI_NETDEV);
                if function.as_deref() != Some(ENI_BDF) {
                    return Err(format!(
                        "{ENI_NETDEV} sits on {function:?}, not on {ENI_BDF}"
                    ));
                }
                let interface = sys.join("class/net").join(ENI_NETDEV);
                (
                    interface.join("address"),
                    ENIS.map(|(_, mac)| mac.to_owned()),
                )
            }
        };
        let shown = fs::read_to_string(&shown).map_err(|error| format!("{shown:?}: {error}"))?;
        let stands = known.iter().position(|known| known == shown.trim());
        stands.ok_or(format!("{shown:?} stands at address {device}"))
    }

    /// Lays device `stands` of the address of `device` there as a new
    /// function on its kernel driver, in the place of the function that stood
    /// at the address: its override as the kernel gives it, its mark one no
    /// function of the tree showed, and the ENI's network as a boot brings it
    /// up.
    fn lay(&mut self, device: usize, stands: usize) -> Result<(), String> {
        let fixture = &self.fixture;
        match device {
            0 => {
                let name = self.controller()?;
                host_change::leave(fixture, BDF, Carried::Controller(&name));
                let serial = VOLUMES[stands].replacen('-', "", 1);
                fixture.controller(&name, BDF, &serial, 4096);
            }
            _ => {
                host_change::leave(fixture, ENI_BDF, Carried::Interface(ENI_NETDEV));
                fixture.netdev(ENI_NETDEV, ENI_BDF, ENIS[stands].1, 0x1003);
                network_up(fixture);
            }
        }
        self.laid += 1;
        host_change::mark(fixture, DEVICES[device], u64::MAX - self.laid);
        Ok(())
    }

    /// The host boots again: every child is gone, the tree names the next
    /// boot, and a new function stands at each address, the other device of
    /// the address at each of `exchanged`.
    fn reboot(&mut self, exchanged: &[usize]) -> Result<(), String> {
        for owner in 0..2 {
            if self.processes[owner].is_some() {
                self.kill(owner)?;
            }
        }
        self.boots += 1;
        let boot = format!("6f2a9a1c-0000-4000-8000-{:012}", 1 + self.boots);
        host_change::boot(&self.fixture, &boot);
        for device in 0..2 {
            let stood = self.standing(device)?;
            let exchanged = exchanged.contains(&device);
            self.lay(device, if exchanged { 1 - stood } else { stood })?;
        }
        Ok(())
    }

    /// The function at the address of `device` leaves inside the boot, and
    /// the other device of the address stands there.
    fn depart(&mut self, device: usize) -> Result<(), String> {
        let stood = self.standing(device)?;
        self.lay(device, 1 - stood)
    }

    /// Runs one action of a trace: a reboot or a departure on the fixture
    /// tree, and every other action against its binder's child.
    fn execute(&mut self, action: &Action) -> Result<(), String> {
        let device = action.device;
        self.outcome.clear();
        match (action.act.as_str(), action.binder, device) {
            ("reboot", None, None) => self.reboot(&action.requested)?,
            ("depart", None, Some(device)) => self.depart(device)?,
            (_, Some(binder), _) => self.step(action, binder)?,
            _ => return Err("a reboot and a departure alone name no binder".into()),
        }
        self.tally.actions.insert(action.act.clone());
        if !self.outcome.is_empty() {
            self.tally.outcomes.insert(self.outcome.clone());
        }
        Ok(())
    }

    /// Runs binder `a`'s action of a trace against its child.
    fn step(&mut self, action: &Action, a: usize) -> Result<(), String> {
        let (device, accept) = (action.device, action.accept);
        let act = action.act.as_str();
        let refused = |result: &str, error: &str| {
            if result.starts_with(error) {
                Ok(())
            } else {
                Err(format!("{act} refused with {result}, not {error}"))
            }
        };
        match act {
            "bindOwner" | "releaseOwner" => {
                if act == "bindOwner" {
                    self.requests[a].clone_from(&action.requested);
                }
                let mode = match (act, self.earlier(a)?) {
                    ("bindOwner", true) => "bindEarlier",
                    ("bindOwner", false) => "bind",
                    _ => "release",
                };
                self.start(a, mode)?;
                if !self.operate(a, "owner", None, true)?.0 {
                    return Err(format!("binder {a} did not take its owner lock"));
                }
            }
            "liveOwnerRefusal" => {
                let live = self.processes[a].take().ok_or("a live owner")?;
                self.start(a, "bind")?;
                let (ok, result) = self.operate(a, "owner", None, true)?;
                self.processes[a] = Some(live);
                if ok {
                    return Err(format!("a second call of binder {a} took its owner lock"));
                }
                refused(&result, "Err(Lock(")?;
                self.outcome = "live-owner-refused".into();
            }
            "crash" => {
                let process = self.processes[a].as_ref().ok_or("a call to kill")?;
                if !process.stopped && process.ahead.is_none() {
                    return Err(format!("binder {a} is not stopped after a step"));
                }
                self.kill(a)?;
                self.tally.deaths += 1;
                let published = self.state_dir(a).join("mappings").exists() && !self.earlier(a)?;
                self.outcome = if published {
                    "crash-after-publish"
                } else {
                    "crash-before-publish"
                }
                .into();
            }
            "bindReturn" | "releaseReturn" | "rollbackReturn" => {
                self.operate(a, act, None, true)?;
                let result = self.returned(a)?;
                let due = self.due[a].take();
                self.ended(a);
                self.outcome = match (act, due) {
                    ("bindReturn", _) => {
                        whole(act, &result, &Ok(None))?;
                        "bound"
                    }
                    ("releaseReturn", Some(due)) => {
                        let outcome = match due {
                            Released::Restored => "fresh-release-restores",
                            Released::Skipped { .. } => "left-passed",
                            Released::Cleared { .. } => "earlier-cleared",
                        };
                        whole(act, &result, &Ok(Some(due)))?;
                        outcome
                    }
                    ("releaseReturn", None) => {
                        return Err(format!("binder {a}'s release read no record"));
                    }
                    _ => {
                        refused(&result, "Err(")?;
                        "rolled-back"
                    }
                }
                .into();
            }
            _ if ACTIONS.contains(&act) => {
                let over = self.processes[a]
                    .as_ref()
                    .is_some_and(|process| process.mode == "bindEarlier");
                if act == "bindPreflight" && over {
                    // The model's first checks hold the read of the earlier
                    // record, which the binder makes at a step of its own
                    // and may end its call behind.
                    let (read, result) = self.operate(a, "readRecord", None, true)?;
                    let returned = match read {
                        true => self.ahead(a, Some("bindPreflight"))?,
                        false => Some(result),
                    };
                    if let Some(result) = returned {
                        refused(&result, "Err(")?;
                        self.ended(a);
                        self.outcome = "preflight-refused".into();
                        return Ok(());
                    }
                }
                let phase = match act {
                    "bindDeviceLock" | "releaseDeviceLock" => {
                        // A bind and a release take a device lock at one
                        // step, so the call that the child runs tells the
                        // two actions apart.
                        let mode = self.processes[a]
                            .as_ref()
                            .map_or("", |process| process.mode);
                        if (mode == "release") != (act == "releaseDeviceLock") {
                            return Err(format!("binder {a}'s call is {mode}"));
                        }
                        "deviceLock"
                    }
                    _ => act,
                };
                let (ok, result) = self.operate(a, phase, device, accept)?;
                self.read_journal(a)?;
                if self.processes[a].is_none() {
                    self.ended(a);
                }
                match (act, ok) {
                    ("publish", true) => self.outcome = "published".into(),
                    ("bindPreflight", true) => {
                        self.over[a] = self.state_dir(a).join("mappings").exists();
                    }
                    ("readRecord", true) => {
                        // The clear of an earlier record restores no device.
                        self.released_names[a] = match self.earlier(a)? {
                            true => BTreeSet::new(),
                            false => self.raw_names(a)?,
                        };
                        self.due[a] = Some(self.release_due(a)?);
                    }
                    ("releaseConsult", true) if self.earlier(a)? => {
                        // The clear judges its devices behind its
                        // consultation, at no step of its own.
                        if let Some(result) = self.ahead(a, Some("unlink"))? {
                            whole(act, &result, &Err(self.clear_refusal(a)?))?;
                            self.ended(a);
                            self.outcome = "clear-refused".into();
                        }
                    }
                    ("networkBatch" | "rollbackNetworkBatch", true) => {
                        self.network_part[a] = (self.network_part[a] + 1) % 4;
                    }
                    (_, true) => {}
                    ("secondCapture", false) => self.outcome = "second-capture-refused".into(),
                    ("setOverride" | "unbind" | "vfioBind", false) => {
                        self.outcome = "driver-refused".into();
                    }
                    ("bindPreflight", false) => {
                        refused(&result, "Err(")?;
                        self.outcome = "preflight-refused".into();
                    }
                    ("bindDeviceLock" | "releaseDeviceLock", false) => {
                        refused(&result, "Err(Lock(")?;
                        self.outcome = "contention-refused".into();
                    }
                    ("consultRecords" | "releaseConsult", false) => {
                        refused(&result, "Err(OtherOwner")?;
                        self.outcome = "other-owner-refused".into();
                    }
                    ("groupGuard", false) => {
                        refused(&result, "Err(VfioGroup")?;
                        self.outcome = "guard-refused".into();
                    }
                    ("readRecord", false) => {
                        if !result.contains("NotFound") {
                            return Err(format!("readRecord refused with {result}"));
                        }
                        self.outcome = "fresh-release-refuses-missing".into();
                    }
                    _ => return Err(format!("{act} refused with {result}")),
                }
            }
            _ => return Err(format!("unknown action {act}")),
        }
        Ok(())
    }

    /// `owner`'s record as [`Mappings::read`] gives it, or `None` without a
    /// file.
    fn record(&self, owner: usize) -> Result<Option<Mappings>, String> {
        let path = mappings_path(&self.state_dir(owner));
        if !path.exists() {
            return Ok(None);
        }
        let read = Mappings::read(&path).map(Some);
        read.map_err(|error| format!("owner {owner}'s record: {error:?}"))
    }

    /// What `owner`'s release returns where it removes the record that it
    /// just read, by that record and the tree. The clear of an earlier
    /// record names the boot that the record's raw line holds. A release of
    /// a record of this boot passes each recorded device whose address
    /// another device holds, and restores where it passes none. Another
    /// function stands wherever one left, so each passed device reads as
    /// taken.
    fn release_due(&self, owner: usize) -> Result<Released, String> {
        if self.earlier(owner)? {
            let raw = fs::read_to_string(mappings_path(&self.state_dir(owner)));
            let raw = raw.map_err(|error| format!("owner {owner}'s record: {error}"))?;
            let boot = raw.lines().find_map(|line| line.strip_prefix("boot="));
            let boot = boot.ok_or(format!("owner {owner}'s record names no boot"))?;
            return Ok(Released::Cleared {
                boot: boot.to_owned(),
            });
        }
        let recorded = self.recorded(owner)?;
        let mut left = Vec::new();
        for device in self.names(owner)? {
            if recorded[device] != self.standing(device)? {
                left.push(Left {
                    bdf: DEVICES[device].to_owned(),
                    eni: device == 1,
                    taken: true,
                });
            }
        }
        Ok(match left.is_empty() {
            true => Released::Restored,
            false => Released::Skipped { left },
        })
    }

    /// The refusal of `owner`'s clear as the binder types it: the first
    /// device of the record, the controller ahead of the ENI, that is off
    /// its kernel driver, with the driver link it shows. A bind passes its
    /// first checks only with each device on its kernel driver, so that
    /// driver is the original one a record names.
    fn clear_refusal(&self, owner: usize) -> Result<BindError, String> {
        for device in self.names(owner)? {
            let (bdf, kernel) = (DEVICES[device], KERNEL_DRIVERS[device]);
            let driver = self.fixture.host.driver_link(bdf);
            if driver != Some(Some(kernel.to_owned())) {
                return Ok(BindError::EarlierBoot(EarlierBoot::Device {
                    bdf: bdf.to_owned(),
                    kernel,
                    recorded: kernel.to_owned(),
                    pci: Some(PCI[device]),
                    driver,
                }));
            }
        }
        Err(format!(
            "each device of owner {owner}'s record is on its kernel driver"
        ))
    }

    /// Whether `owner`'s record is of an earlier boot: it names another boot
    /// than the tree's `boot_id`. False without a record.
    fn earlier(&self, owner: usize) -> Result<bool, String> {
        let Some(record) = self.record(owner)? else {
            return Ok(false);
        };
        let boot = self.fixture.host.proc.join("sys/kernel/random/boot_id");
        let boot = fs::read_to_string(&boot).map_err(|error| format!("{boot:?}: {error}"))?;
        Ok(record.boot != boot.trim())
    }

    /// The device `owner`'s record names at each address, 0 or 1 of
    /// [`VOLUMES`] by its serial and of [`ENIS`] by its ID, and 0 at an
    /// address the record does not name.
    fn recorded(&self, owner: usize) -> Result<[usize; 2], String> {
        let mut recorded = [0, 0];
        let Some(record) = self.record(owner)? else {
            return Ok(recorded);
        };
        let unknown = |name: &str| format!("owner {owner}'s record names {name}");
        if let Some(nvme) = &record.nvme {
            let volumes = VOLUMES.map(|volume| volume.replacen('-', "", 1));
            let named = volumes.iter().position(|serial| *serial == nvme.serial);
            recorded[0] = named.ok_or_else(|| unknown(&nvme.serial))?;
        }
        if let Some(eni) = &record.eni {
            let named = ENIS.iter().position(|(id, _)| *id == eni.eni.id);
            recorded[1] = named.ok_or_else(|| unknown(&eni.eni.id))?;
        }
        Ok(recorded)
    }

    /// The devices the lines of `owner`'s record file name, read without
    /// the record's parser; empty without a file.
    fn raw_names(&self, owner: usize) -> Result<BTreeSet<usize>, String> {
        let raw = match fs::read_to_string(mappings_path(&self.state_dir(owner))) {
            Ok(raw) => raw,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
            Err(error) => return Err(format!("owner {owner}'s record: {error}")),
        };
        let names = |line: String| raw.lines().any(|found| found == line);
        Ok([format!("nvme.bdf={BDF}"), format!("eni.bdf={ENI_BDF}")]
            .into_iter()
            .enumerate()
            .filter_map(|(device, line)| names(line).then_some(device))
            .collect())
    }

    /// The devices `owner`'s record names as [`Mappings::read`] gives it;
    /// empty without a file.
    fn names(&self, owner: usize) -> Result<BTreeSet<usize>, String> {
        let Some(mappings) = self.record(owner)? else {
            return Ok(BTreeSet::new());
        };
        let bdfs = mappings
            .nvme
            .iter()
            .map(|nvme| &nvme.bdf)
            .chain(mappings.eni.iter().map(|eni| &eni.eni.bdf));
        bdfs.map(|bdf| {
            DEVICES
                .iter()
                .position(|device| device == bdf)
                .ok_or(format!("owner {owner}'s record names {bdf}"))
        })
        .collect()
    }

    /// Each device on `vfio-pci` is named by exactly one owner's readable
    /// record.
    fn census(&self) -> Result<(), String> {
        let owners = [self.names(0)?, self.names(1)?];
        for (device, bdf) in DEVICES.iter().enumerate() {
            let records = owners
                .iter()
                .filter(|names| names.contains(&device))
                .count();
            if self.fixture.host.driver(bdf).as_deref() == Some(VFIO) && records != 1 {
                return Err(format!(
                    "census: {bdf} is on vfio-pci under {records} records"
                ));
            }
        }
        Ok(())
    }

    /// The child holding the lock file at `path`, by the lock lines of each
    /// child's `/proc/<pid>/fdinfo`, or -1 for a lock a nonblocking probe
    /// takes. A lock the probe cannot take fails: a process outside both
    /// children holds it, or the file's device number differs from the one
    /// the kernel's lock lines print.
    fn lock_holder(&self, path: &Path) -> Result<i64, String> {
        let Ok(meta) = fs::metadata(path) else {
            return Ok(-1);
        };
        let (major, minor) = (libc::major(meta.dev()), libc::minor(meta.dev()));
        let key = format!("{major:02x}:{minor:02x}:{}", meta.ino());
        let mut holders = Vec::new();
        for (owner, process) in self.processes.iter().enumerate() {
            let Some(process) = process else { continue };
            let io = |error: io::Error| error.to_string();
            for fd in fs::read_dir(format!("/proc/{}/fdinfo", process.child.id())).map_err(io)? {
                let info = fs::read_to_string(fd.map_err(io)?.path()).unwrap_or_default();
                let locked = info
                    .lines()
                    .filter_map(|line| line.strip_prefix("lock:"))
                    .any(|lock| lock.split_whitespace().nth(5) == Some(key.as_str()));
                if locked {
                    holders.push(owner as i64);
                }
            }
        }
        match holders[..] {
            [holder] => Ok(holder),
            [] => {
                // The probe's descriptor holds the lock while open, so no
                // test spawns a child meanwhile.
                let live = Live::enter();
                let probe = File::open(path).map(|file| file.try_lock());
                drop(live);
                match probe {
                    Ok(Ok(())) => Ok(-1),
                    other => Err(format!(
                        "{path:?} is locked and no child's fdinfo names {key}: {other:?}"
                    )),
                }
            }
            _ => Err(format!("{path:?} has holders {holders:?}")),
        }
    }

    /// The child holding an open group guard of `bdf`, or -1.
    fn guard_holder(&self, bdf: &str) -> Result<i64, String> {
        for (owner, process) in self.processes.iter().enumerate() {
            let Some(process) = process else { continue };
            let Some((fd, inode, rdev)) = process.guards.get(bdf) else {
                continue;
            };
            let open = fs::metadata(format!("/proc/{}/fd/{fd}", process.child.id()));
            if !open.is_ok_and(|meta| meta.ino() == *inode && meta.rdev() == *rdev) {
                return Err(format!("binder {owner} closed its guard of {bdf}"));
            }
            return Ok(owner as i64);
        }
        Ok(-1)
    }

    /// The ENI's network state as the model codes it: one bit each for its
    /// MTU, link state, addresses, routes and resolved next hops.
    fn network(&self) -> Result<i64, String> {
        let net = self.fixture.host.sys.join("class/net").join(ENI_NETDEV);
        let neighbors = self.fixture.root.join("neigh").join(ENI_NETDEV);
        let hops = "{\"dst\":\"10.0.1.9\",\"lladdr\":\"0a:00:00:00:01:09\",\"state\":[\"REACHABLE\"]}\n\
                    {\"dst\":\"10.0.1.1\",\"lladdr\":\"0a:00:00:00:01:01\",\"state\":[\"REACHABLE\"]}\n";
        let mut code = 0;
        for (bit, path, reset, restored) in [
            (1, net.join("mtu"), "1500\n", "9001\n"),
            (2, net.join("flags"), "0x1002\n", "0x1003\n"),
            (4, net.join("addresses"), "", ADDRESSES),
            (8, net.join("routes"), "", ROUTES),
            (16, neighbors, "", hops),
        ] {
            let found = fs::read_to_string(&path).map_err(|error| format!("{path:?}: {error}"))?;
            match found.as_str() {
                found if found == restored => code += bit,
                found if found == reset => {}
                found => return Err(format!("{path:?} holds {found:?}")),
            }
        }
        Ok(code)
    }

    /// What the children and the fixture tree show, under the names of the
    /// model's state.
    fn observed(&self) -> Result<Value, String> {
        self.census()?;
        let sets = |sets: &[BTreeSet<usize>; 2]| json!([sets[0], sets[1]]);
        let mut present = Vec::new();
        let mut raw_records = Vec::new();
        for owner in 0..2 {
            let raw = self.raw_names(owner)?;
            present.push(mappings_path(&self.state_dir(owner)).exists());
            raw_records.push(i64::from(raw.contains(&0)) + 2 * i64::from(raw.contains(&1)));
        }
        let mut owners = Vec::new();
        for owner in 0..2 {
            let holder = self.lock_holder(&self.state_dir(owner).join("bind.lock"))?;
            if holder != -1 && holder != owner as i64 {
                return Err(format!("binder {holder} holds owner {owner}'s lock"));
            }
            owners.push(holder != -1);
        }
        let (mut locks, mut guards, mut driver, mut overrides) = (vec![], vec![], vec![], vec![]);
        for (device, bdf) in DEVICES.iter().enumerate() {
            let lock = self.fixture.device_locks().join(format!("{bdf}.lock"));
            locks.push(self.lock_holder(&lock)?);
            guards.push(self.guard_holder(bdf)?);
            let kernel = KERNEL_DRIVERS[device];
            driver.push(match self.fixture.host.driver(bdf).as_deref() {
                Some(name) if name == kernel => 0,
                None => 1,
                Some(VFIO) => 2,
                other => return Err(format!("{bdf} is on {other:?}")),
            });
            overrides.push(
                match self.fixture.host.driver_override(bdf).flatten().as_deref() {
                    None => 0,
                    Some(VFIO) => 2,
                    Some(name) if name == kernel => 3,
                    other => return Err(format!("{bdf} has the override {other:?}")),
                },
            );
        }
        Ok(json!({
            "owner": owners,
            "locks": locks,
            "guards": guards,
            "present": present,
            "records": sets(&[self.names(0)?, self.names(1)?]),
            "rawRecords": raw_records,
            "earlier": [self.earlier(0)?, self.earlier(1)?],
            "recorded": [self.recorded(0)?, self.recorded(1)?],
            "serial": [self.standing(0)?, self.standing(1)?],
            "over": self.over,
            "driver": driver,
            "overrides": overrides,
            "network": self.network()?,
            "networkPart": self.network_part,
            "moved": sets(&self.moved),
            "releasedNames": sets(&self.released_names),
            "releaseWrites": self.release_writes,
            "outcome": self.outcome,
        }))
    }
}

/// Requires `result`, a call's result as its child printed it, to be `due`
/// whole: its name and what it holds, a device, a driver and a boot among
/// them.
fn whole(act: &str, result: &str, due: &Result<Option<Released>, BindError>) -> Result<(), String> {
    let due = format!("{due:?}");
    if result == due {
        return Ok(());
    }
    Err(format!("{act} returned {result}, not {due}"))
}

/// Rewrites ITF's `#bigint`, `#set` and `#tup` values as numbers and arrays,
/// a set's members in ascending order.
fn plain(value: &mut Value) {
    match value {
        Value::Object(map) if map.contains_key("#bigint") => {
            *value = map["#bigint"]
                .as_str()
                .unwrap()
                .parse::<i64>()
                .unwrap()
                .into();
        }
        Value::Object(map) if map.contains_key("#set") || map.contains_key("#tup") => {
            let ordered = map.contains_key("#tup");
            let mut members = map.values_mut().next().unwrap().take();
            plain(&mut members);
            if !ordered {
                let members = members.as_array_mut().unwrap();
                members.sort_by_key(|member| member.to_string());
            }
            *value = members;
        }
        Value::Object(map) => map.values_mut().for_each(plain),
        Value::Array(list) => list.iter_mut().for_each(plain),
        _ => {}
    }
}

impl Replay {
    /// Replays `trace` and returns the count of its actions. The trace must
    /// record this model's digest, one state per action of its recipe after
    /// the initial state, and in each state the recipe's action. The error
    /// names the first action whose step or state differs.
    fn run(&mut self, trace: &str) -> Result<usize, String> {
        let mut trace: Value = serde_json::from_str(trace).map_err(|error| error.to_string())?;
        plain(&mut trace);
        let meta = &trace["#meta"]["binder"];
        let digest: String = Sha256::digest(MODEL)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        if meta["model_sha256"] != digest {
            return Err("fixture model digest".into());
        }
        let recipe = meta["recipe"].as_array().ok_or("fixture recipe")?;
        let states = trace["states"].as_array().ok_or("fixture states")?;
        if states.len() != recipe.len() + 1 {
            return Err("fixture recipe length".into());
        }
        for (at, state) in states.iter().enumerate() {
            if at > 0 {
                let action = Action::of(&state["binderCase::binder::last"])
                    .map_err(|field| format!("action {at}: {field}"))?;
                if state["mbt::actionTaken"] != action.act.as_str()
                    || recipe[at - 1] != action.recipe().as_str()
                {
                    return Err(format!("action {at}: recipe"));
                }
                self.execute(&action)
                    .map_err(|error| format!("action {at} {}: {error}", action.act))?;
            }
            let observed = self
                .observed()
                .map_err(|error| format!("action {at}: {error}"))?;
            let model = &state["binderCase::binder::st"];
            let observed = observed.as_object().unwrap();
            for (field, seen) in observed {
                if model[field] != *seen {
                    return Err(format!(
                        "action {at}: {field} is {seen}, the model has {}",
                        model[field]
                    ));
                }
            }
            // Each field of the model's state is compared but its step
            // counter and its request sets.
            let fields = model.as_object().into_iter().flat_map(|model| model.keys());
            let unseen = fields
                .filter(|field| !["pc", "requests"].contains(&field.as_str()))
                .find(|field| !observed.contains_key(*field));
            if let Some(field) = unseen {
                return Err(format!("action {at}: the replay observes no {field}"));
            }
        }
        Ok(recipe.len())
    }
}

/// Replays the fixture `name`, which must hold `count` actions, and returns
/// what it ran.
fn replayed(name: &str, trace: &str, count: usize) -> Result<Tally, String> {
    let mut replay = Replay::new();
    let ran = replay
        .run(trace)
        .map_err(|error| format!("{name}: {error}"))?;
    if ran != count {
        return Err(format!(
            "{name}: the fixture holds {ran} actions, not {count}"
        ));
    }
    Ok(std::mem::take(&mut replay.tally))
}

/// Replays each fixture of `traces`, each on a fixture tree of its own,
/// requires the campaign's coverage, the coverage of the trace of a boot's
/// change and that each action and each outcome of the tables stands in one
/// of the traces, and prints the count the `quint` lane's judge reads.
fn replay_all(traces: [(&str, &str, usize); 3]) {
    let names = |names: &[&str]| -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    };
    let (actions, outcomes) = (ACTIONS.len() - BOOT, OUTCOMES.len() - BOOT);
    let mut all = Tally::default();
    let mut ran = 0;
    for (name, trace, count) in traces {
        let tally = replayed(name, trace, count).unwrap_or_else(|error| panic!("{error}"));
        ran += count;
        if name == "campaign" {
            assert_eq!(tally.actions, names(&ACTIONS[..actions]));
            assert_eq!(tally.outcomes, names(&OUTCOMES[..outcomes]));
            assert_eq!(tally.deaths, CAMPAIGN_DEATHS);
        }
        if name == "boot_change" {
            assert!(tally.actions.is_superset(&names(&ACTIONS[actions..])));
            assert!(tally.outcomes.is_superset(&names(&OUTCOMES[outcomes..])));
        }
        all.actions.extend(tally.actions);
        all.outcomes.extend(tally.outcomes);
    }
    assert_eq!(all.actions, names(&ACTIONS));
    assert_eq!(all.outcomes, names(&OUTCOMES));
    println!(
        "core replay: traces={} actions={ran} agreement=all",
        traces.len()
    );
}

/// The tables name the model's actions, in its order, and its outcomes but
/// a refused guard: each `action` the model declares but `init`, the shared
/// `commit` and the scheduler's `step`, and each text the model writes but
/// `init` and an action's name.
#[test]
fn the_tables_name_every_action_and_outcome_of_the_model() {
    let model = std::str::from_utf8(MODEL).unwrap();
    let declared: Vec<&str> = model
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("action "))
        .filter_map(|rest| rest.split(['(', ' ', ':']).next())
        .filter(|name| !["init", "commit", "step"].contains(name))
        .collect();
    assert_eq!(declared, ACTIONS);
    let written: BTreeSet<&str> = model
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(|line| line.split('"').skip(1).step_by(2))
        .filter(|text| !text.is_empty() && *text != "init" && !declared.contains(text))
        .collect();
    let outcomes: BTreeSet<&str> = OUTCOMES.into_iter().chain(["guard-refused"]).collect();
    assert_eq!(written, outcomes);
}

/// A binder's real process takes each action of the committed traces but
/// `reboot`, `depart` and `crash`, which the supervisor does, in the traces'
/// order, and the state the model gives stands after each. Each trace runs on
/// a fixture tree of its own.
#[test]
fn committed_traces_replay() {
    replay_all(FIXTURES);
}

/// The supervisor binds each child's socket, and each child connects to
/// it, in a fixture tree whose path alone is longer than a socket address
/// holds: one component of 108 bytes passes the limit wherever the
/// scratch base lies.
#[test]
fn a_trace_replays_in_a_tree_whose_path_is_longer_than_a_socket_address() {
    let base = crate::scratch::own_dir(&temp_base(), "bind-replay", 0o700);
    let long = base.join("d".repeat(108));
    fs::create_dir(&long).unwrap();
    let mut replay = Replay::under(&long);
    let actions = replay.run(LOCK_GAP_PREFIX).unwrap();
    assert!(replay.spawned > 0 && actions > 0);
    drop(replay);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn a_release_reports_its_result_under_a_base_and_socket_name_outside_utf_8() {
    use std::os::unix::ffi::OsStrExt;

    with_non_utf8_base(|base| {
        let mut replay = Replay::under(base);
        let socket = Path::new(OsStr::from_bytes(b"socket-\xff"));
        replay.start_on(0, "release", socket).unwrap();
        replay.operate(0, "owner", None, true).unwrap();
        assert_eq!(
            replay.lock_holder(&replay.state_dir(0).join(LOCK_NAME)),
            Ok(0)
        );
        let (ok, result) = replay.operate(0, "readRecord", None, true).unwrap();
        assert!(
            !ok && result.starts_with("Err(Mappings(Io(") && result.contains("NotFound"),
            "{result}"
        );
    });
}

/// Quint regenerates each trace; the committed fixture must equal it, so
/// the replay of the committed fixtures replays the model's traces.
#[test]
#[ignore = "generated binder traces; the quint lane runs it with Quint on PATH"]
fn generated_traces_replay() {
    let out = crate::scratch::own_dir(&temp_base(), "binder-replay", 0o700);
    let out = std::path::absolute(&out).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let status = status_quiet(
        tools("binder_fixtures")
            .current_dir(&root)
            .args(["--quint", "quint"])
            .arg("--output")
            .arg(&out),
    )
    .unwrap();
    assert!(status.success(), "trace generation completed");
    let generated = FIXTURES.map(|(name, committed, count)| {
        let generated = fs::read_to_string(out.join(format!("{name}.itf.json"))).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&generated).unwrap(),
            serde_json::from_str::<Value>(committed).unwrap(),
            "{name}: the committed trace differs from the model's"
        );
        (name, generated, count)
    });
    let _ = fs::remove_dir_all(&out);
    replay_all(
        generated
            .each_ref()
            .map(|(name, trace, count)| (*name, trace.as_str(), *count)),
    );
}

/// The lock-gap prefix with `edit` applied to its parsed trace.
fn edited(edit: impl FnOnce(&mut Value)) -> String {
    edited_of(LOCK_GAP_PREFIX, edit)
}

/// `trace` with `edit` applied to its parsed form.
fn edited_of(trace: &str, edit: impl FnOnce(&mut Value)) -> String {
    let mut trace: Value = serde_json::from_str(trace).unwrap();
    edit(&mut trace);
    trace.to_string()
}

const STATE: &str = "binderCase::binder::st";
const LAST: &str = "binderCase::binder::last";

/// A model state that differs from the processes and the tree in one field
/// fails at its action and names the field: a device lock's holder, a
/// driver, an owner lock, the action's outcome and the device that stands
/// at an address. So does a field of the model's state that the replay does
/// not observe.
#[test]
fn an_altered_model_state_fails_at_its_action() {
    let minus_one = json!({"#bigint": "-1"});
    type Edit<'e> = (usize, Box<dyn Fn(&mut Value) + 'e>, &'e str);
    let cases: [Edit<'_>; 6] = [
        (
            3,
            Box::new(|st| st["locks"][0] = minus_one.clone()),
            "action 3: locks is [0,-1], the model has [-1,-1]",
        ),
        (
            0,
            Box::new(|st| st["driver"][1] = json!({"#bigint": "2"})),
            "action 0: driver is [0,0], the model has [0,2]",
        ),
        (
            5,
            Box::new(|st| st["owner"][1] = json!(false)),
            "action 5: owner is [true,true], the model has [true,false]",
        ),
        (
            7,
            Box::new(|st| st["outcome"] = json!("")),
            "action 7: outcome is \"contention-refused\", the model has \"\"",
        ),
        (
            0,
            Box::new(|st| st["serial"][0] = json!({"#bigint": "1"})),
            "action 0: serial is [0,0], the model has [1,0]",
        ),
        (
            0,
            Box::new(|st| st["held"] = json!([])),
            "action 0: the replay observes no held",
        ),
    ];
    for (at, edit, error) in cases {
        let trace = edited(|trace| edit(&mut trace["states"][at][STATE]));
        assert_eq!(Replay::new().run(&trace).unwrap_err(), error);
    }
}

/// A trace of another model text, a trace cut short of its recipe, a state
/// whose action differs from its recipe entry, and a trace cut by its last
/// action together with that action's recipe entry are refused.
#[test]
fn a_stale_model_a_cut_trace_and_an_action_off_its_recipe_are_refused() {
    type Edit = (fn(&mut Value), &'static str);
    let cases: [Edit; 4] = [
        (
            |trace| trace["#meta"]["binder"]["model_sha256"] = json!("0"),
            "fixture model digest",
        ),
        (
            |trace| drop(trace["states"].as_array_mut().unwrap().pop()),
            "fixture recipe length",
        ),
        (
            |trace| trace["#meta"]["binder"]["recipe"][2] = json!("bindDeviceLock(0, 1)"),
            "action 3: recipe",
        ),
        (
            |trace| trace["states"][2]["mbt::actionTaken"] = json!("publish"),
            "action 2: recipe",
        ),
    ];
    for (edit, error) in cases {
        assert_eq!(Replay::new().run(&edited(edit)).unwrap_err(), error);
    }
    // The trace that lost its last action with that action's recipe entry
    // replays to its end, and its count of actions refuses it.
    let cut = edited(|trace| {
        trace["states"].as_array_mut().unwrap().pop();
        let recipe = &mut trace["#meta"]["binder"]["recipe"];
        recipe.as_array_mut().unwrap().pop();
    });
    let (name, _, count) = FIXTURES[1];
    assert_eq!(
        replayed(name, &cut, count).err().as_deref(),
        Some("lock_gap_prefix: the fixture holds 6 actions, not 7")
    );
}

/// A trace that asks for the consultation where the binder's next step is
/// its device lock fails at that action: the children's step order stands
/// for the model's step counter.
#[test]
fn a_trace_that_skips_a_step_of_the_binder_fails_at_that_action() {
    let trace = edited(|trace| {
        trace["#meta"]["binder"]["recipe"][2] = json!("consultRecords(0)");
        let state = &mut trace["states"][3];
        state["mbt::actionTaken"] = json!("consultRecords");
        state[LAST]["act"] = json!("consultRecords");
        state[LAST]["device"] = json!({"#bigint": "-1"});
    });
    let error = Replay::new().run(&trace).unwrap_err();
    assert!(
        error.starts_with("action 3 consultRecords: binder 0's next step is ")
            && error.contains("deviceLock"),
        "{error}"
    );
}

/// An action under another's label, or with a number the model does not
/// write, fails at that action. A release's device lock named as a bind's,
/// with the state behind it as it was, meets a child that runs a release. A
/// reboot that names the binder -2 where the model writes -1, and one that
/// exchanges an address 2, are no actions of the model.
#[test]
fn an_action_under_another_label_or_with_a_number_outside_the_model_fails_at_that_action() {
    let relabeled = edited_of(BOOT_CHANGE, |trace| {
        let entry = &mut trace["#meta"]["binder"]["recipe"][55];
        assert_eq!(*entry, "releaseDeviceLock(1, 0)");
        *entry = json!("bindDeviceLock(1, 0)");
        let state = &mut trace["states"][56];
        state["mbt::actionTaken"] = json!("bindDeviceLock");
        state[LAST]["act"] = json!("bindDeviceLock");
    });
    assert_eq!(
        Replay::new().run(&relabeled).unwrap_err(),
        "action 56 bindDeviceLock: binder 1's call is release"
    );
    let unnamed = edited_of(BOOT_CHANGE, |trace| {
        let last = &mut trace["states"][12][LAST];
        assert_eq!(last["act"], "reboot");
        last["binder"] = json!({"#bigint": "-2"});
    });
    assert_eq!(
        Replay::new().run(&unnamed).unwrap_err(),
        "action 12: last.binder"
    );
    let third = edited_of(BOOT_CHANGE, |trace| {
        let entry = &mut trace["#meta"]["binder"]["recipe"][11];
        assert_eq!(*entry, "reboot(Set(1))");
        *entry = json!("reboot(Set(1, 2))");
        let exchanged = &mut trace["states"][12][LAST]["requested"]["#set"];
        let exchanged = exchanged.as_array_mut().unwrap();
        exchanged.push(json!({"#bigint": "2"}));
    });
    assert_eq!(
        Replay::new().run(&third).unwrap_err(),
        "action 12: last.requested"
    );
}

/// A report that the supervisor reads ahead of its step is stored only as
/// the stop before the step its caller names. A release with no record
/// stands behind its owner lock: its next stop is the read of its record,
/// which is no stop before `unlink`, and the `done` of that read is no stop
/// before a step at all.
#[test]
fn a_report_read_ahead_that_is_no_stop_before_the_named_step_is_refused() {
    let mut replay = Replay::new();
    replay.start(0, "release").unwrap();
    replay.operate(0, "owner", None, true).unwrap();
    let error = replay.ahead(0, Some("unlink")).unwrap_err();
    let went = "binder 0's call went on to Report { kind: \"ready\", phase: \"readRecord\"";
    assert!(error.starts_with(went), "{error}");
    // The child runs the read it stopped before and reports it.
    let process = replay.processes[0].as_mut().unwrap();
    process.send("execute", true).unwrap();
    let error = replay.ahead(0, Some("readRecord")).unwrap_err();
    let went = "binder 0's call went on to Report { kind: \"done\", phase: \"readRecord\"";
    assert!(error.starts_with(went), "{error}");
}

/// A kill at a stop that the supervisor read ahead. Behind the admitted
/// consultation of binder 1's clear, the child waits before `unlink`; the
/// model's `crash` there ends the call, frees its locks and leaves the
/// earlier record, so the kill reads as one before a record of this boot.
#[test]
fn a_kill_at_a_stop_read_ahead_frees_the_locks_and_leaves_the_earlier_record() {
    let consulted = 34;
    let cut = edited_of(BOOT_CHANGE, |trace| {
        let states = trace["states"].as_array_mut().unwrap();
        states.truncate(consulted + 1);
        let recipe = &mut trace["#meta"]["binder"]["recipe"];
        recipe.as_array_mut().unwrap().truncate(consulted);
        assert_eq!(recipe[consulted - 1], "releaseConsult(1)");
    });
    let mut replay = Replay::new();
    assert_eq!(replay.run(&cut), Ok(consulted));
    let ahead = replay.processes[1].as_ref().unwrap().ahead.as_ref();
    let ahead = ahead.map(|ready| (ready.kind.as_str(), ready.phase.as_str()));
    assert_eq!(ahead, Some(("ready", "unlink")));
    let mut due = replay.observed().unwrap();
    assert_eq!(
        (
            &due["owner"],
            &due["locks"],
            &due["present"],
            &due["earlier"]
        ),
        (
            &json!([false, true]),
            &json!([-1, 1]),
            &json!([true, true]),
            &json!([false, true])
        ),
        "(the owner locks, the device locks, the records and the earlier ones behind the consultation)"
    );
    let crash = json!({"act": "crash", "binder": 1, "device": -1, "requested": [], "accept": true});
    replay.execute(&Action::of(&crash).unwrap()).unwrap();
    due["owner"][1] = json!(false);
    due["locks"][1] = json!(-1);
    due["outcome"] = json!("crash-before-publish");
    assert_eq!(replay.observed().unwrap(), due);
    assert_eq!(replay.tally.deaths, 1);
}

/// A call's result is read whole. Each of these carries the name of the due
/// result over another device, another boot or another driver and is
/// refused, and the due result passes.
#[test]
fn a_result_of_the_due_name_over_another_device_boot_or_driver_is_refused() {
    let passed = Left {
        bdf: ENI_BDF.to_owned(),
        eni: true,
        taken: true,
    };
    let unmet = EarlierBoot::Device {
        bdf: BDF.to_owned(),
        kernel: "nvme",
        recorded: "nvme".to_owned(),
        pci: Some(PCI[0]),
        driver: Some(None),
    };
    let device =
        format!("bdf: \"{BDF}\", kernel: \"nvme\", recorded: \"nvme\", pci: Some((7439, 32865))");
    type Case = (Result<Option<Released>, BindError>, String, String);
    let cases: [Case; 3] = [
        (
            Ok(Some(Released::Skipped { left: vec![passed] })),
            format!("[Left {{ bdf: \"{ENI_BDF}\", eni: true, taken: true }}]"),
            format!("[Left {{ bdf: \"{BDF}\", eni: false, taken: true }}]"),
        ),
        (
            Ok(Some(Released::Cleared {
                boot: "6f2a9a1c-0000-4000-8000-000000000001".to_owned(),
            })),
            "\"6f2a9a1c-0000-4000-8000-000000000001\"".to_owned(),
            "\"6f2a9a1c-0000-4000-8000-000000000002\"".to_owned(),
        ),
        (
            Err(BindError::EarlierBoot(unmet)),
            "Some(None)".to_owned(),
            "Some(Some(\"vfio-pci\"))".to_owned(),
        ),
    ];
    let text = |at: usize, held: &str| match at {
        0 => format!("Ok(Some(Skipped {{ left: {held} }}))"),
        1 => format!("Ok(Some(Cleared {{ boot: {held} }}))"),
        _ => format!("Err(EarlierBoot(Device {{ {device}, driver: {held} }}))"),
    };
    for (at, (due, same, other)) in cases.into_iter().enumerate() {
        let (same, other) = (text(at, &same), text(at, &other));
        assert_eq!(whole("the call", &same, &due), Ok(()));
        assert_eq!(
            whole("the call", &other, &due).unwrap_err(),
            format!("the call returned {other}, not {same}")
        );
    }
}

/// The ENI's MAC on an interface that sits on another function shows no
/// device at the ENI's address: the observation reads the interface through
/// the function it sits on.
#[test]
fn the_eni_s_mac_on_an_interface_of_another_function_is_no_device_at_its_address() {
    let replay = Replay::new();
    assert_eq!(replay.standing(1), Ok(0));
    let host = &replay.fixture.host;
    let device = host.sys.join("class/net").join(ENI_NETDEV).join("device");
    fs::remove_file(&device).unwrap();
    symlink(host.pci(BDF), &device).unwrap();
    assert_eq!(
        replay.standing(1).unwrap_err(),
        format!("{ENI_NETDEV} sits on Some(\"{BDF}\"), not on {ENI_BDF}")
    );
}

/// A second owner's record of a device on `vfio-pci` fails the census of
/// the next observation. Binder 0 is killed after its record; a bind for
/// owner 1 that consults no other directory then records and moves the same
/// devices.
#[test]
fn two_readable_records_of_a_device_on_vfio_fail_the_census() {
    let mut trace: Value = serde_json::from_str(CAMPAIGN).unwrap();
    let states = trace["states"].as_array().unwrap();
    let killed = states
        .iter()
        .position(|state| state[STATE]["outcome"] == "crash-after-publish")
        .unwrap();
    trace["states"].as_array_mut().unwrap().truncate(killed + 1);
    let recipe = &mut trace["#meta"]["binder"]["recipe"];
    recipe.as_array_mut().unwrap().truncate(killed);
    let mut replay = Replay::new();
    assert_eq!(replay.run(&trace.to_string()), Ok(killed));
    // The bind's locks are closed again before any child is spawned.
    let live = Live::enter();
    let host = replay.fixture.host.clone();
    let binder = Binder {
        kernel: FakeKernel::new(&host),
        state_dir: replay.state_dir(1),
        host,
    };
    let manifest = Fixture::manifest_of(&binder.host);
    let metadata = FakeMetadata::new();
    binder
        .bind(&BindRequest {
            device: Some(DeviceRequest::ebs(VOLUME)),
            eni: Some(EniRequest {
                id: ENI,
                peers: &PEERS,
                metadata: &metadata,
            }),
            posture: ALLOWLISTED,
            wc: &manifest,
            others: &[],
        })
        .unwrap();
    drop(live);
    assert_eq!(
        replay.observed().unwrap_err(),
        format!("census: {BDF} is on vfio-pci under 2 records")
    );
}
