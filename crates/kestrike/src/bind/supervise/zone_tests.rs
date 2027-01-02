//! The zone link's cases with real programs: the hosts of one zone on one machine, each a supervisor's
//! shell in a fresh process of this test executable with its own address on the loopback interface, its own
//! partition and its own state directory, over one store directory. A host's child is the shell's stub, which
//! writes a `Serving` frame or none and idles, or, for the standby, this test executable on the library's
//! own wait (`waited_under_a_supervisor` of the host's standby cases), which publishes through the relay of
//! an owner's process, takes its nominations from its inbox pipe and prints what its takeover came to.
//!
//! A case lays the zone out, starts its hosts, acts on them from outside (a kill, a peers file that states an
//! address nobody holds, a datagram of its own) and reads what each supervisor said and recorded. A case
//! silences an agent by the addresses of a peers file alone: no switch of the product does it. The two
//! controls at the file's end run a wrong agent at the standby, which a plant of the test build gives: one
//! that is handed nothing of its zone, and one that says the loss learned at each send. The detector
//! bounds of every case are short, a window of 200 ms, so a case shows a notice sooner than a zone under a
//! shipped window gives one.
//!
//! Behind them stand the cases of the link's parts, each in this process: the peers file's form, its refusals
//! and its two rules on partitions, the file a host makes from its own key, the port's bounded take, the
//! syncs' worker, the starts that a link which is not kept ends, and the agent of a host alone.

use std::ffi::OsStr;
use std::fs::{self, DirBuilder};
use std::io;
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::os::fd::RawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::super::OwnerLock;
use super::super::authority_tests::{private, states};
use super::super::held_directory::HeldDirectory;
use super::super::mappings_tests;
use super::agent::{PLANTED, Planted};
use super::frames::{Ends, INBOX_NAME};
use super::peers::{ENTRY_NAME, Own, PEERS_NAME, Peer, Peers, Unadmitted, Unmade, install, made};
use super::port::{Port, TAKES, taken};
use super::syncs::Syncs;
use super::tests::{CHILD_DEADLINE, STUB, exited, policy, until};
use super::{
    Alone, Failed, Linked, Program, RECORD_NAME, REPORT_NAME, Stopped, StoreDirectory, Supervision,
    Unlinked, ZoneRecords, agent_alone, supervise,
};
use crate::exact_child::{self, ExactChild};
use crate::failover::arbiter::Partition;
use crate::failover::assignment_tests::sample;
use crate::failover::attachments::InstanceId;
use crate::failover::detect::ObservationGeneration;
use crate::failover::detect::beat::{self, BeatKey};
use crate::failover::detect::host::ProbeRequest;
use crate::failover::detect::probe::{self, Message, ProbeKey};
use crate::failover::records::{Host, ShardRecord, VolumeId};
use crate::failover::report::{ClockTrust, Ended, HostReport, Members, Phase, Reader, ReportKey};
use crate::failover::restart::tests::volume_id;
use crate::failover::standbys::Zone as ZoneNumber;
use crate::failover::takeover::tests::{c_host, shard_record};
use crate::failover::zone_loop::directory::{
    Color, DirectoryRefusal, DirectoryState, HostEntry, Placement,
};
use crate::host::incarnation::tests::standby::waited_under_a_supervisor;
use crate::host::link::{Incarnation, STATUS_LEN, Status, StatusCell, encode_status};
use crate::host::time_namespace::Source;
use crate::host::zone_link::{Stated, ZoneLink};
use crate::net::ownership::{ActivatedEpoch, Shard};
use crate::soak::store::{SHARD, lay_shard_record};
use crate::storage::portable::PhysicalClock;
use crate::storage::portable::scripted::ScriptedClock;

/// The detector window of the cases' zones, 200 ms, with a jitter of 100 ms and a count of 3.
const WINDOW_US: u64 = 200_000;
const JITTER_US: u64 = 100_000;
const SUSPICION: u32 = 3;
/// The cases' sync period, 100 ms.
const SYNC_US: u64 = 100_000;
/// The silent window the cases' settings state, which the rule holds above two windows and twice the status
/// staleness bound.
const SILENT_US: u64 = 7_000_000;
/// The port of every host's agent; the hosts differ in their addresses.
const PORT: u16 = 7_400;
/// How long a case that expects no nomination looks for one: fifteen windows, a multiple of the time a
/// nomination takes under the cases' bounds.
const QUIET: Duration = Duration::from_millis(3_000);

/// The act of a host whose child serves: it traps its stop, writes its `Serving` frame, marks its start and
/// idles.
const SERVES: &str = "t,f=serving,b,i";
/// The act of a host whose child publishes nothing.
const IDLES: &str = "t,b,i";
/// The act of the standby's host: its child is this test executable on the library's wait.
const WAITS: &str = "b,e=wait";

/// The record of the cases' zone: the fixtures' shard record, which names the fixtures' owner and C as its
/// standby, under the shard a lab supervisor admits its child's statuses for.
fn zone_record() -> ShardRecord {
    ShardRecord {
        shard: Shard::new(SHARD).unwrap(),
        ..shard_record()
    }
}

/// One listed host of a case's zone.
struct Seat {
    host: Host,
    partition: u32,
    /// The stub's directory, with the state directory below it.
    dir: PathBuf,
    address: SocketAddrV4,
    key: [u8; 32],
    instance: String,
    /// The host's state in the zone's directory, as each peers file of the case lists it.
    state: DirectoryState,
    /// The store directory the host's setting names, where it is another than the zone's.
    store: Option<PathBuf>,
}

impl Seat {
    /// This host's line of a peers file, which states `address` for its agent.
    fn peer(&self, address: SocketAddrV4) -> Peer {
        let placement = Placement {
            zone: ZoneNumber(1),
            partition: Partition(self.partition),
            color: Color(0),
        };
        Peer {
            entry: HostEntry {
                host: self.host,
                instance: InstanceId::new(&self.instance).unwrap(),
                placement,
                state: self.state,
            },
            address,
            heartbeat: BeatKey::derive(&self.key),
            probe: ProbeKey::derive(&self.key),
        }
    }

    fn text(&self, name: &str) -> String {
        match fs::read_to_string(self.dir.join(name)) {
            Ok(text) => text,
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => panic!("read {name}: {error}"),
        }
    }

    /// What the host's supervisor said on its error stream, whole lines alone.
    fn said(&self) -> Vec<String> {
        let said = self.text("said");
        let whole = said.rfind('\n').map_or("", |end| &said[..end]);
        whole.lines().map(str::to_owned).collect()
    }
}

impl Seat {
    /// The record's lines of the host's supervisor.
    fn record(&self) -> Vec<String> {
        let record = match fs::read_to_string(self.dir.join("state").join(RECORD_NAME)) {
            Ok(record) => record,
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => panic!("read the record: {error}"),
        };
        let whole = record.rfind('\n').map_or("", |end| &record[..end]);
        whole.lines().map(str::to_owned).collect()
    }

    /// The process IDs of the host's children, in the order of their starts.
    fn children(&self) -> Vec<i32> {
        let pid = |line: &str| line.split(' ').nth(2).and_then(|pid| pid.parse().ok());
        self.text("starts").lines().filter_map(pid).collect()
    }

    /// The report the file of the host's state directory holds, under the report key of the host's key.
    fn report(&self) -> Option<HostReport> {
        let bytes = fs::read(self.dir.join("state").join(REPORT_NAME)).ok()?;
        let key = ReportKey::derive(&self.key);
        Reader::default().accept(&bytes, |_| Some(key)).ok()
    }
}

/// One case's zone: the store directory and the listed hosts.
struct Zone {
    dir: PathBuf,
    store: PathBuf,
    seats: Vec<Seat>,
}

impl Zone {
    /// A zone that lists a host for each `(number, partition)` of `listed`, each with a state directory that
    /// holds what a lab host's does for the fixtures' volume under a key of its own, and whose store holds
    /// `records`. No peers file is written: [`Zone::linked`] and [`Zone::view`] write them.
    fn laid(tag: &str, listed: &[(u64, u32)], records: &[ShardRecord]) -> Self {
        let owner = fs::metadata("/proc/self").unwrap().uid();
        let dir = crate::scratch::own_dir(&states(owner), tag, 0o700);
        let store = dir.join("store");
        DirBuilder::new().mode(0o700).create(&store).unwrap();
        for record in records {
            lay_shard_record(&store, record);
        }
        // Each case's process has addresses of its own on the loopback network, so two cases that run at one
        // time share none.
        let [high, low] = (std::process::id() as u16).to_be_bytes();
        let seat = |(at, &(number, partition)): (usize, &(u64, u32))| {
            let seat = dir.join(format!("host-{number}"));
            let state = seat.join("state");
            DirBuilder::new().mode(0o700).create(&seat).unwrap();
            DirBuilder::new().mode(0o700).create(&state).unwrap();
            let key = [0x60 + at as u8; 32];
            let instance = format!("i-0{:016x}", number);
            let mut mappings = mappings_tests::sample(None);
            mappings.nvme.as_mut().unwrap().volume = volume_id().as_str().to_owned();
            mappings.write(&state.join("mappings")).unwrap();
            let assignment = crate::failover::assignment::Assignment {
                instance: instance.clone(),
                volume: volume_id().as_str().to_owned(),
                ..sample()
            };
            private(&state.join("host.key"), &key);
            private(&state.join("assignment"), &assignment.sign(&key).unwrap());
            Seat {
                host: Host::new(number).unwrap(),
                partition,
                dir: seat,
                address: SocketAddrV4::new(Ipv4Addr::new(127, high, low, at as u8 + 1), PORT),
                key,
                instance,
                state: DirectoryState::Active,
                store: None,
            }
        };
        let seats = listed.iter().enumerate().map(seat).collect();
        Self { dir, store, seats }
    }

    /// An address of the case's own that no socket holds: what a peers file states for a host its reader is
    /// cut from.
    fn nowhere(&self, at: usize) -> SocketAddrV4 {
        let [a, b, c, _] = self.seats[0].address.ip().octets();
        SocketAddrV4::new(Ipv4Addr::new(a, b, c, 200 + at as u8), PORT)
    }

    /// Writes the peers file of the host at `at` at `version`: its own line, and a line for each other host
    /// with its own address, or with an address nobody holds for each host in `cut`.
    fn view(&self, at: usize, version: u64, cut: &[usize]) {
        let own = &self.seats[at];
        let others: Vec<Peer> = (self.seats.iter().enumerate())
            .filter(|(other, _)| *other != at)
            .map(|(other, seat)| match cut.contains(&other) {
                true => seat.peer(self.nowhere(other)),
                false => seat.peer(seat.address),
            })
            .collect();
        let state = HeldDirectory::open(&own.dir.join("state")).unwrap();
        let installed = install(
            &state,
            (version, ZoneNumber(1)),
            &own.peer(own.address),
            &others,
        );
        installed.unwrap_or_else(|refused| panic!("the peers file of host {at}: {refused:?}"));
    }

    /// Writes each host's peers file with every host's own address.
    fn linked(&self) {
        (0..self.seats.len()).for_each(|at| self.view(at, 1, &[]));
    }
}

impl Drop for Zone {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            fs::remove_dir_all(&self.dir).unwrap();
        }
    }
}

/// The zone link of the host `host` over the store directory `store`, under the cases' bounds.
fn link_of(host: Host, store: &Path) -> ZoneLink {
    let stated = Stated {
        host,
        port: PORT,
        store: store.to_owned(),
        window_us: WINDOW_US,
        jitter_us: JITTER_US,
        suspicion: SUSPICION,
        sync_us: SYNC_US,
        silent_us: SILENT_US,
        clock_error_us: 0,
    };
    ZoneLink::new(stated).expect("the cases' setting keeps every rule")
}

/// The clock provider a host's word names: `trusted` reads trusted at every read, `doubt` untrusted, and
/// `none` hands the shell no provider.
fn clock_of(word: &str) -> Option<Box<dyn PhysicalClock>> {
    match word {
        "trusted" => Some(ScriptedClock::trusted()),
        "doubt" => Some(ScriptedClock::untrusted()),
        _ => None,
    }
}

/// An error stream that appends each write to a file, so the case's process reads what a host's supervisor
/// said while it runs.
struct Appended(fs::File);

impl io::Write for Appended {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        io::Write::write_all(&mut self.0, bytes)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// One host of a case, in this test executable: where the case's process started the process with a host's
/// words in its environment, the process runs that host's supervision to its stop, over the host's state
/// directory and the zone's store, with the stub as its child under the host's act, and writes what the
/// shell said to the host's `said` file and how the supervision ended to its `ended` file. The stop is the
/// host's `stop` file. Returns `false` in a process that no case started so.
fn seated() -> bool {
    let Some(dir) = std::env::var_os("ZONE_SEAT_DIR").map(PathBuf::from) else {
        return false;
    };
    let word =
        |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("the host's word {name}"));
    // A control's host runs a planted agent: its clock word ends with the plant's name.
    let clock = word("ZONE_SEAT_CLOCK");
    let (clock, planted) = match clock.split_once('+') {
        Some((clock, "hears-nothing")) => (clock.to_owned(), Some(Planted::HearsNothing)),
        Some((clock, "says-each-send")) => (clock.to_owned(), Some(Planted::SaysEachSend)),
        Some((_, plant)) => panic!("no plant of the name {plant}"),
        None => (clock, None),
    };
    PLANTED.set(planted);
    let host = Host::new(word("ZONE_SEAT_HOST").parse().unwrap()).unwrap();
    let link = link_of(host, Path::new(&word("ZONE_SEAT_STORE")));
    let act = word("ZONE_SEAT_ACT");
    let record = zone_record();
    let words = |incarnation: Incarnation, ended: Option<Ended>, _: bool, status: RawFd| {
        let serving = Status {
            phase: Phase::Serving,
            tenure: Some((
                record.generation,
                ActivatedEpoch::new(record.attempts).unwrap(),
            )),
            ..Status::idle(record.shard, volume_id(), (1, incarnation), Phase::Serving)
        };
        let mut frame = [0; STATUS_LEN];
        assert_eq!(encode_status(&serving, &mut frame), Ok(STATUS_LEN));
        let name = format!("frame-{}-serving", incarnation.get());
        fs::write(dir.join(name), frame).unwrap();
        let (incarnation, status) = (incarnation.get().to_string(), status.to_string());
        let own = [
            incarnation.as_str(),
            super::word(ended),
            act.as_str(),
            status.as_str(),
        ];
        let words = ["-c", STUB, "stub"]
            .map(std::ffi::OsString::from)
            .into_iter();
        let own = own.map(std::ffi::OsString::from);
        words
            .chain([dir.as_os_str().to_owned()])
            .chain(own)
            .collect()
    };
    let mut said = fs::OpenOptions::new();
    said.create(true).append(true);
    let mut err = Appended(said.open(dir.join("said")).unwrap());
    let (stop, done) = (AtomicBool::new(false), AtomicBool::new(false));
    let ended = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(Ordering::Acquire) && !dir.join("stop").exists() {
                std::thread::sleep(Duration::from_millis(5));
            }
            stop.store(true, Ordering::Release);
        });
        let ended = supervise(Supervision {
            state: &dir.join("state"),
            volume: volume_id(),
            instance: InstanceId::new(&word("ZONE_SEAT_INSTANCE")).unwrap(),
            program: Program {
                path: Path::new("/bin/sh"),
                words: &words,
                exited: &exited,
            },
            policy: policy(),
            time: &Source::INITIAL,
            cell: &StatusCell::default(),
            ranges: &[],
            stop: &stop,
            err: &mut err,
            zone: Some(Linked {
                link: &link,
                clock: clock_of(&clock),
                records: Box::new(StoreDirectory::of(&link)),
            }),
        });
        done.store(true, Ordering::Release);
        ended
    });
    let ended = match ended {
        Ok(Stopped::Requested) => "stopped".to_owned(),
        Ok(Stopped::Last(code)) => format!("last {code}"),
        Err(failed) => format!("failed {failed}"),
    };
    fs::write(dir.join("ended"), ended).unwrap();
    true
}

/// The standby's child of a case, in this test executable: where the stub started the process by its step
/// `e=wait`, the process takes the two ends its starter left it as an owner's process does, runs the
/// library's wait of the fixtures' named standby beside the relay of an owner's process, prints what that
/// wait's takeover came to, and idles until a signal ends it. Returns `false` in a process that no stub
/// started so.
fn waiting_child() -> bool {
    let word = |name: &str| std::env::var(name).ok();
    if word("INBOX_CHILD_ACT").as_deref() != Some("wait") {
        return false;
    }
    let word = |name: &str| word(name).unwrap_or_else(|| panic!("the stub's word {name}"));
    let incarnation = Incarnation::new(word("INBOX_CHILD_RUN").parse().unwrap()).unwrap();
    let status: RawFd = word("INBOX_CHILD_STATUS").parse().unwrap();
    let inbox = std::env::var_os(INBOX_NAME);
    let ends = match Ends::taken(Some(status), inbox.as_deref()) {
        Ok(Some(ends)) => ends,
        refused => panic!("the child's ends: {refused:?}"),
    };
    let rest = Duration::from_millis(20);
    let lab = Shard::new(SHARD).unwrap();
    println!(
        "{}",
        waited_under_a_supervisor(&ends, incarnation, (rest, lab))
    );
    // The stop's signal ends the process here, under its default action, inside the bound of a case's
    // fresh process.
    let ends_at = Instant::now() + CHILD_DEADLINE;
    while Instant::now() < ends_at {
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

/// The hosts of a case that run, each with the supervisor's process the case started for it.
struct Running<'z> {
    zone: &'z Zone,
    hosts: Vec<(usize, ExactChild)>,
}

impl<'z> Running<'z> {
    /// Starts the host at each `(at, act, clock)` of `hosts` on the case `id`, and waits until each said the
    /// values its link runs under.
    fn started(zone: &'z Zone, id: &str, hosts: &[(usize, &str, &str)]) -> Self {
        let exe = std::env::current_exe().expect("this executable's path");
        let mut running = Vec::new();
        for &(at, act, clock) in hosts {
            let seat = &zone.seats[at];
            fs::write(seat.dir.join("exe"), exe.as_os_str().as_encoded_bytes()).unwrap();
            fs::write(seat.dir.join("case"), id).unwrap();
            let number = seat.host.get().to_string();
            let env: [(&str, &OsStr); 6] = [
                ("ZONE_SEAT_DIR", seat.dir.as_os_str()),
                ("ZONE_SEAT_HOST", OsStr::new(&number)),
                ("ZONE_SEAT_INSTANCE", OsStr::new(&seat.instance)),
                (
                    "ZONE_SEAT_STORE",
                    seat.store.as_deref().unwrap_or(&zone.store).as_os_str(),
                ),
                ("ZONE_SEAT_ACT", OsStr::new(act)),
                ("ZONE_SEAT_CLOCK", OsStr::new(clock)),
            ];
            let child = ExactChild::spawn(id, &env).expect("the host's process");
            running.push((at, child));
        }
        for &(at, _, _) in hosts {
            let seat = &zone.seats[at];
            until("the host's link in force", || {
                let said = seat.said();
                assert_eq!(seat.text("ended"), "", "host {at} ended: {said:?}");
                (said.iter().any(|line| line.contains("zone link in force"))).then_some(())
            });
        }
        Self {
            zone,
            hosts: running,
        }
    }

    /// Kills the supervisor of the host at `at` and that host's children with no signal they could answer.
    fn kill(&mut self, at: usize) {
        let place = (self.hosts.iter()).position(|(host, _)| *host == at);
        let (_, supervisor) = self.hosts.remove(place.expect("a host that runs"));
        let _ = supervisor.kill();
        for pid in self.zone.seats[at].children() {
            // SAFETY: `kill` sends a signal to one process ID and touches no memory of this process.
            let _ = unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }

    /// Asks each host that still runs to stop and waits for its process's end.
    fn stopped(self) {
        for (at, _) in &self.hosts {
            fs::write(self.zone.seats[*at].dir.join("stop"), b"").unwrap();
        }
        for (at, supervisor) in self.hosts {
            let outcome = supervisor.finish(Instant::now() + Duration::from_secs(30));
            let ended = self.zone.seats[at].text("ended");
            assert_eq!(ended, "stopped", "host {at} ended {outcome:?}");
        }
    }
}

/// The lines of `said` that state a loss learned, each without the shell's prefix.
fn learned(said: &[String]) -> Vec<String> {
    let line = |line: &String| {
        line.split_once("loss-learned ")
            .map(|(_, fields)| fields.to_owned())
    };
    said.iter().filter_map(line).collect()
}

/// The value of `field` in a line, to the next space.
fn field<'l>(line: &'l str, field: &str) -> &'l str {
    let (_, behind) = line
        .split_once(field)
        .unwrap_or_else(|| panic!("{field} in {line:?}"));
    behind.split(' ').next().unwrap_or_default()
}

/// The line the standby's child printed of its takeover, as the supervisor's record holds it, where it
/// printed one.
fn took_over(standby: &Seat) -> Option<String> {
    let record = standby.record();
    let printed = |line: &String| {
        line.split_once(" text=takeover ")
            .map(|(_, text)| text.to_owned())
    };
    record.iter().find_map(printed)
}

/// The places of the cases' four hosts.
const OWNER: usize = 0;
const STANDBY: usize = 1;
const FIRST: usize = 2;
const SECOND: usize = 3;

/// The cases' zone of four: the fixtures' owner, its named standby and two further hosts, each in a partition
/// of its own.
fn four() -> [(u64, u32); 4] {
    let owner = zone_record().owner.get();
    [
        (owner, 1),
        (c_host().get(), 2),
        (owner + 500, 3),
        (owner + 600, 4),
    ]
}

/// The four hosts of a case as they run where none is in doubt: the owner's child serves, the standby's
/// waits, the two others idle, and each host's clock reads trusted.
const SOUND: [(usize, &str, &str); 4] = [
    (OWNER, SERVES, "trusted"),
    (STANDBY, WAITS, "trusted"),
    (FIRST, IDLES, "trusted"),
    (SECOND, IDLES, "trusted"),
];

/// Waits until the supervisor's record of the host `seat` holds a `status` line of `phase`, and then for
/// five windows more, in which each agent that runs has sent and taken heartbeats.
fn settled(seat: &Seat, phase: &str) {
    let tail = format!(" phase={phase}");
    until("the child's status", || {
        let record = seat.record();
        let stands = |line: &String| line.starts_with("status ") && line.ends_with(&tail);
        record.iter().any(stands).then_some(())
    });
    std::thread::sleep(Duration::from_micros(5 * WINDOW_US));
}

/// Waits up to `within` for `reached` to return a value, and says `missing` where it returned none.
fn inside<T>(
    within: Duration,
    missing: &str,
    mut reached: impl FnMut() -> Option<T>,
) -> Result<T, String> {
    let bound = Instant::now() + within;
    loop {
        if let Some(value) = reached() {
            return Ok(value);
        }
        if Instant::now() >= bound {
            return Err(missing.to_owned());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// How long the judge of a loss learned waits for each of its two lines.
const LEARNED: Duration = Duration::from_secs(20);

/// The judge of one loss learned at the standby of `zone`, inside `within` for each of its two lines: its
/// supervisor said one line of the owner's target, with the votes of the hosts at `voters` in their
/// partitions, the age of the owner's last heartbeat where the standby `heard` one and `none` where it
/// heard none, and a publication no later than the send; and its child's takeover of that target, taken by
/// the supervisor's pipe, was refused `unfenced`.
fn learned_once(
    zone: &Zone,
    voters: &[usize],
    heard: bool,
    within: Duration,
) -> Result<(), String> {
    let (standby, record) = (&zone.seats[STANDBY], zone_record());
    let line = inside(
        within,
        "the standby's supervisor said no loss learned",
        || learned(&standby.said()).into_iter().next(),
    )?;
    let owner = record.owner.get().to_string();
    let mut votes: Vec<String> = (voters.iter())
        .map(|&at| format!("{}@{}", zone.seats[at].host.get(), zone.seats[at].partition))
        .collect();
    votes.sort();
    let mut said: Vec<&str> = field(&line, "votes=").split(',').collect();
    said.sort_unstable();
    let stated = [
        (field(&line, "host="), owner.clone()),
        (field(&line, "shard="), record.shard.get().to_string()),
        (
            field(&line, "generation="),
            record.generation.get().to_string(),
        ),
        (field(&line, "owner="), owner.clone()),
        (field(&line, "attempts="), record.attempts.to_string()),
        (field(&line, "concluded="), "lost-by-votes".to_owned()),
    ];
    if let Some((said, expected)) = stated.iter().find(|(said, expected)| said != expected) {
        return Err(format!("the line states {said} for {expected}: {line}"));
    }
    if said != votes {
        return Err(format!(
            "the line states the votes {said:?} for {votes:?}: {line}"
        ));
    }
    let number = |name: &str| field(&line, name).parse::<u64>();
    let (Ok(published), Ok(at)) = (number("published_at_us="), number("at_us=")) else {
        return Err(format!("the line's times are no numbers: {line}"));
    };
    // A silence of the suspicion's count of windows, less the window the last heartbeat fell in.
    let silent = u64::from(SUSPICION - 1) * WINDOW_US;
    let aged = match (heard, field(&line, "heartbeat_age_us=")) {
        (false, age) => age == "none",
        (true, age) => age.parse::<u64>().is_ok_and(|age_us| age_us >= silent),
    };
    if published > at || !aged {
        return Err(format!(
            "the line's times do not stand in their order: {line}"
        ));
    }
    let took = inside(within, "the standby's child printed no takeover", || {
        took_over(standby)
    })?;
    let refused = format!(
        "kind=Some(Takeover) outcome=Some(Refused) check=Some(Unfenced) road=supervisor-pipe shard={} \
         generation={} owner={owner} attempts={}",
        record.shard.get(),
        record.generation.get(),
        record.attempts,
    );
    if took != refused {
        return Err(format!("the child's takeover came to: {took}"));
    }
    // Five windows on, the nomination's later sends have added no line.
    std::thread::sleep(Duration::from_micros(5 * WINDOW_US));
    match learned(&standby.said()).len() {
        1 => Ok(()),
        lines => Err(format!("{lines} lines for one nomination")),
    }
}

/// The judge of a zone in which nobody is nominated: for [`QUIET`], no supervisor of `zone` says a loss
/// learned, and the standby's child prints no takeover.
fn nobody_nominated(zone: &Zone) -> Result<(), String> {
    let bound = Instant::now() + QUIET;
    while Instant::now() < bound {
        for (at, seat) in zone.seats.iter().enumerate() {
            if let Some(line) = learned(&seat.said()).into_iter().next() {
                return Err(format!("host {at} said a loss learned: {line}"));
            }
        }
        if let Some(took) = took_over(&zone.seats[STANDBY]) {
            return Err(format!("the standby's child took over: {took}"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// Runs `case` as the case `id` in a fresh process, unless this process is a host or a standby's child of
/// that case, which then runs as what it was started as.
fn staged(id: &str, case: impl FnOnce()) {
    if waiting_child() || seated() {
        return;
    }
    exact_child::run(id, CHILD_DEADLINE, case);
}

/// The case with real programs: four supervisors, each with its own address, partition and state directory,
/// over one store whose record names the first owner and the second its standby. The owner's supervisor and
/// its child are killed with no signal they could answer. The standby's agent reads the owner silent, the
/// two other hosts vote DEAD from their two partitions, and the agent nominates: its supervisor says the
/// loss learned once, with both votes, and the nomination reaches the standby's waiting child through its
/// inbox pipe, whose takeover stops at its fence check, since nothing fenced the owner. A supervisor whose
/// agent heard no peer would say nothing and leave the child waiting.
#[test]
fn the_standby_s_agent_nominates_a_killed_owner_on_two_votes_and_its_child_s_takeover_stops_at_the_fence_check()
 {
    const ID: &str = "bind::supervise::zone_tests::the_standby_s_agent_nominates_a_killed_owner_on_two_votes_and_its_child_s_takeover_stops_at_the_fence_check";
    staged(ID, || {
        let zone = Zone::laid("zone-loss", &four(), &[zone_record()]);
        zone.linked();
        let mut running = Running::started(&zone, ID, &SOUND);
        settled(&zone.seats[STANDBY], "Standby");
        running.kill(OWNER);
        assert_eq!(learned_once(&zone, &[FIRST, SECOND], true, LEARNED), Ok(()));
        for at in [FIRST, SECOND] {
            assert_eq!(
                learned(&zone.seats[at].said()),
                [""; 0],
                "host {at} stands by for nothing"
            );
        }
        running.stopped();
    });
}

/// Control: an owner that is whole holds. All four hosts run and hear each other, nobody is killed, and for
/// fifteen windows no agent says a loss learned and the standby's child takes nothing over; the owner's
/// record shows its child serving with no end.
#[test]
fn an_owner_that_is_whole_holds_and_nobody_is_nominated() {
    const ID: &str =
        "bind::supervise::zone_tests::an_owner_that_is_whole_holds_and_nobody_is_nominated";
    staged(ID, || {
        let zone = Zone::laid("zone-whole", &four(), &[zone_record()]);
        zone.linked();
        let running = Running::started(&zone, ID, &SOUND);
        settled(&zone.seats[STANDBY], "Standby");
        tracking(&zone, &[OWNER, STANDBY, FIRST, SECOND], ClockTrust::Trusted);
        assert_eq!(nobody_nominated(&zone), Ok(()));
        let record = zone.seats[OWNER].record();
        assert!(
            record.iter().any(|line| line.ends_with(" phase=Serving"))
                && !record.iter().any(|line| line.starts_with("end ")),
            "the owner serves on: {record:?}"
        );
        running.stopped();
    });
}

/// Control: one peer alone that cannot hear the owner nominates nobody. The owner's peers file states an
/// address nobody holds for the standby, so the standby alone hears nothing of the owner and suspects it,
/// while the two other hosts hear it and answer so. No quorum of DEAD votes forms.
#[test]
fn one_peer_alone_that_cannot_hear_the_owner_nominates_nobody() {
    const ID: &str =
        "bind::supervise::zone_tests::one_peer_alone_that_cannot_hear_the_owner_nominates_nobody";
    staged(ID, || {
        let zone = Zone::laid("zone-one-deaf", &four(), &[zone_record()]);
        zone.linked();
        zone.view(OWNER, 1, &[STANDBY]);
        let running = Running::started(&zone, ID, &SOUND);
        settled(&zone.seats[STANDBY], "Standby");
        tracking(&zone, &[OWNER, STANDBY, FIRST, SECOND], ClockTrust::Trusted);
        assert_eq!(nobody_nominated(&zone), Ok(()));
        running.stopped();
    });
}

/// Control: a standby that is cut from everybody nominates nobody. Each other host's peers file states an
/// address nobody holds for the standby, and the standby's own states one for each of them. The owner is
/// killed: the standby reads it silent, no vote reaches it, and it names nobody.
#[test]
fn a_standby_that_is_cut_from_everybody_nominates_nobody() {
    const ID: &str =
        "bind::supervise::zone_tests::a_standby_that_is_cut_from_everybody_nominates_nobody";
    staged(ID, || {
        let zone = Zone::laid("zone-cut-standby", &four(), &[zone_record()]);
        for at in [OWNER, FIRST, SECOND] {
            zone.view(at, 1, &[STANDBY]);
        }
        zone.view(STANDBY, 1, &[OWNER, FIRST, SECOND]);
        let mut running = Running::started(&zone, ID, &SOUND);
        settled(&zone.seats[STANDBY], "Standby");
        running.kill(OWNER);
        until("the standby's count of its one silent peer", || {
            let read = detector(&zone.seats[STANDBY])?;
            (read == (1, 1, Some(ClockTrust::Trusted))).then_some(())
        });
        assert_eq!(nobody_nominated(&zone), Ok(()));
        running.stopped();
    });
}

/// Control: a prober whose clock is in doubt casts no DEAD vote. The first of the two other hosts runs under
/// a clock that reads untrusted, so it answers the standby's probe of the killed owner UNKNOWN, and the one
/// DEAD vote of the second is no quorum: nobody is nominated.
#[test]
fn a_prober_whose_clock_is_in_doubt_casts_no_vote_and_nobody_is_nominated() {
    const ID: &str = "bind::supervise::zone_tests::a_prober_whose_clock_is_in_doubt_casts_no_vote_and_nobody_is_nominated";
    staged(ID, || {
        let zone = Zone::laid("zone-doubt", &four(), &[zone_record()]);
        zone.linked();
        let mut hosts = SOUND;
        hosts[FIRST].2 = "doubt";
        let mut running = Running::started(&zone, ID, &hosts);
        settled(&zone.seats[STANDBY], "Standby");
        tracking(&zone, &[FIRST], ClockTrust::Untrusted);
        tracking(&zone, &[STANDBY, SECOND], ClockTrust::Trusted);
        running.kill(OWNER);
        assert_eq!(nobody_nominated(&zone), Ok(()));
        running.stopped();
    });
}

/// Control: a standby whose own clock is in doubt nominates nobody, though both other hosts vote DEAD.
#[test]
fn a_standby_whose_clock_is_in_doubt_nominates_nobody() {
    const ID: &str =
        "bind::supervise::zone_tests::a_standby_whose_clock_is_in_doubt_nominates_nobody";
    staged(ID, || {
        let zone = Zone::laid("zone-doubt-standby", &four(), &[zone_record()]);
        zone.linked();
        let mut hosts = SOUND;
        hosts[STANDBY].2 = "none";
        let mut running = Running::started(&zone, ID, &hosts);
        settled(&zone.seats[STANDBY], "Standby");
        tracking(&zone, &[STANDBY], ClockTrust::Untrusted);
        tracking(&zone, &[FIRST, SECOND], ClockTrust::Trusted);
        running.kill(OWNER);
        assert_eq!(nobody_nominated(&zone), Ok(()));
        running.stopped();
    });
}

/// A boot of a host as its heartbeats name it: the nonce and the wall-clock stamp.
#[derive(Clone, Copy)]
struct Boot {
    nonce: [u8; 16],
    booted_at_us: u64,
}

/// The case's own socket at the address of a host whose supervisor the case killed: what stands at that
/// address once the host's agent is gone. It speaks the two codecs in the host's name, under the host's own
/// keys or under keys the host does not hold, as the case says.
struct Voice<'z> {
    zone: &'z Zone,
    at: usize,
    socket: UdpSocket,
}

impl<'z> Voice<'z> {
    /// The socket at the address of the host at `at`, bound once the killed agent's socket is gone.
    fn of(zone: &'z Zone, at: usize) -> Self {
        let socket = until("the killed host's address", || {
            UdpSocket::bind(zone.seats[at].address).ok()
        });
        socket.set_nonblocking(true).unwrap();
        Self { zone, at, socket }
    }

    /// Sends each other host one heartbeat of `boot` with the sequence `sequence`, sealed under the
    /// heartbeat key of `key`: a healthy host's, which owns no shard and acknowledges no heartbeat.
    fn beat(&self, boot: Boot, sequence: u64, key: &[u8; 32]) {
        let header = beat::Header {
            host: self.zone.seats[self.at].host,
            boot: boot.nonce,
            booted_at_us: boot.booted_at_us,
            sequence,
            ack: 0,
            io: 0,
            completions: 0,
            pending: 0,
            ack_boot: [0; 16],
            healthy: true,
        };
        let key = BeatKey::derive(key);
        for (other, seat) in self.zone.seats.iter().enumerate() {
            if other == self.at {
                continue;
            }
            let mut bytes = [0; beat::HEADER_LEN + 32];
            let len = beat::encode(&header, &[], seat.host, &key, &mut bytes).unwrap();
            let _ = self.socket.send_to(&bytes[..len], seat.address);
        }
    }

    /// Sends heartbeats of `boot` under `key` to each other host, one every 40 ms, for as long as `during`
    /// runs, and returns what `during` returned.
    fn speaking<T>(&self, boot: Boot, key: &[u8; 32], during: impl FnOnce() -> T) -> T {
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut sequence = 0;
                while !done.load(Ordering::Acquire) {
                    sequence += 1;
                    self.beat(boot, sequence, key);
                    std::thread::sleep(Duration::from_millis(40));
                }
            });
            let returned = during();
            done.store(true, Ordering::Release);
            returned
        })
    }

    /// Sends the host at `to` the probe request `request` of the boot `boot` in this host's name, under this
    /// host's probe key, with one bit of its tag turned where `turned`.
    fn ask(&self, to: usize, request: ProbeRequest, boot: Boot, turned: bool) {
        let (own, seat) = (&self.zone.seats[self.at], &self.zone.seats[to]);
        let key = ProbeKey::derive(&own.key);
        let message = Message::Request(request);
        let mut bytes = probe::encode(&message, boot.nonce, own.host, seat.host, &key);
        if turned {
            bytes[probe::LEN - 1] ^= 1;
        }
        let _ = self.socket.send_to(&bytes, seat.address);
    }

    /// The probe messages the socket holds that the host at `from` sealed for this host, in their order.
    /// Every other datagram the socket holds is read and dropped, the heartbeats of the hosts that run among
    /// them.
    /// The requests that the replies in the socket name, in their order: each reply the host at `from`
    /// sealed for this host. Every other datagram the socket holds is read and dropped: the heartbeats of the
    /// hosts that run, and the requests and asks that a host's own detector sends to this address.
    fn answers(&self, from: usize) -> Vec<ProbeRequest> {
        let (own, seat) = (&self.zone.seats[self.at], &self.zone.seats[from]);
        let mut answers = Vec::new();
        let mut bytes = [0; beat::MAX_LEN + 1];
        while let Ok((len, sender)) = self.socket.recv_from(&mut bytes) {
            if len != probe::LEN || sender != std::net::SocketAddr::V4(seat.address) {
                continue;
            }
            let key = |host: Host| (host == seat.host).then(|| ProbeKey::derive(&seat.key));
            if let Ok((_, _, Message::Reply { request, .. })) =
                probe::decode(&bytes[..len], own.host, key)
            {
                answers.push(request);
            }
        }
        answers
    }
}

/// The wall clock in microseconds since the Unix epoch.
fn wall_us() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| since.as_micros() as u64)
}

/// Control: a heartbeat of an earlier boot is not heard. The owner's supervisor and its child are killed, and
/// the case speaks at the owner's address under the owner's own key. While it sends the heartbeats of a
/// later boot of that host, every host hears the owner and nobody is nominated. From the moment it sends an
/// earlier boot's alone, whose stamp stands below the ones each host admitted and which acknowledge no
/// heartbeat, the hosts hear nothing of the owner: the standby's agent learns the loss on two votes, as it
/// does of an owner that sends nothing. An agent that took an earlier boot's heartbeat for the owner's
/// would go on reading it alive.
#[test]
fn a_heartbeat_of_an_earlier_boot_is_not_heard_and_the_loss_is_learned_on_two_votes() {
    const ID: &str = "bind::supervise::zone_tests::a_heartbeat_of_an_earlier_boot_is_not_heard_and_the_loss_is_learned_on_two_votes";
    staged(ID, || {
        let zone = Zone::laid("zone-earlier-boot", &four(), &[zone_record()]);
        zone.linked();
        let mut running = Running::started(&zone, ID, &SOUND);
        settled(&zone.seats[STANDBY], "Standby");
        let later = Boot {
            nonce: [0x7e; 16],
            booted_at_us: wall_us() + 1_000_000,
        };
        let earlier = Boot {
            nonce: [0x7d; 16],
            booted_at_us: 1,
        };
        running.kill(OWNER);
        let voice = Voice::of(&zone, OWNER);
        let key = zone.seats[OWNER].key;
        let heard = voice.speaking(later, &key, || nobody_nominated(&zone));
        assert_eq!(heard, Ok(()), "a later boot's heartbeats are the owner's");
        let unheard = voice.speaking(earlier, &key, || {
            learned_once(&zone, &[FIRST, SECOND], true, LEARNED)
        });
        assert_eq!(unheard, Ok(()));
        running.stopped();
    });
}

/// Control: a datagram with a wrong seal is not heard and draws no answer. The owner's supervisor and its
/// child are killed, and the case speaks at the owner's address: heartbeats of a later boot of the owner
/// under a key the owner does not hold, and to the first of the two other hosts a probe request in the
/// owner's name, on the standby, with one bit of its tag turned. That host answers the request with
/// nothing, and no host hears the owner, so the standby's agent learns the loss on two votes. The same
/// request under the owner's seal then draws that host's reply, which names the request: the socket
/// answers what verifies, and nothing else.
#[test]
fn a_datagram_with_a_wrong_seal_is_not_heard_and_draws_no_answer() {
    const ID: &str = "bind::supervise::zone_tests::a_datagram_with_a_wrong_seal_is_not_heard_and_draws_no_answer";
    staged(ID, || {
        let zone = Zone::laid("zone-wrong-seal", &four(), &[zone_record()]);
        zone.linked();
        let mut running = Running::started(&zone, ID, &SOUND);
        settled(&zone.seats[STANDBY], "Standby");
        let later = Boot {
            nonce: [0x7e; 16],
            booted_at_us: wall_us() + 1_000_000,
        };
        let standby = &zone.seats[STANDBY];
        let request = ProbeRequest {
            suspect: standby.host,
            partition: Partition(standby.partition),
            generation: ObservationGeneration(1),
            cycle: 1,
            round: 1,
            issued: 1,
        };
        running.kill(OWNER);
        let voice = Voice::of(&zone, OWNER);
        let unheard = voice.speaking(later, &[0x11; 32], || {
            for _ in 0..5 {
                voice.ask(FIRST, request, later, true);
                std::thread::sleep(Duration::from_micros(WINDOW_US));
            }
            let answers = voice.answers(FIRST);
            assert_eq!(
                answers,
                [],
                "a request that does not verify draws no answer"
            );
            learned_once(&zone, &[FIRST, SECOND], true, LEARNED)
        });
        assert_eq!(unheard, Ok(()));
        voice.ask(FIRST, request, later, false);
        let answered = until("the first host's reply to the request", || {
            voice.answers(FIRST).into_iter().next()
        });
        assert_eq!(answered, request);
        running.stopped();
    });
}

/// The other side of a silent agent: an owner whose agent alone is not heard serves on. The owner's peers
/// file states an address nobody holds for each other host, so no heartbeat and no vote of its agent reaches
/// them, while its child serves and publishes. The three others read the owner silent, the standby's agent
/// learns the loss on two votes and its child's takeover stops at its fence check, since the owner holds.
/// The owner's child is the one the supervisor started first and has no end in the record, and the
/// supervisor's report goes on: a later seal of it names that child's tenure.
#[test]
fn an_owner_whose_agent_alone_is_not_heard_serves_on_and_its_supervisor_goes_on_with_its_record() {
    const ID: &str = "bind::supervise::zone_tests::an_owner_whose_agent_alone_is_not_heard_serves_on_and_its_supervisor_goes_on_with_its_record";
    staged(ID, || {
        let zone = Zone::laid("zone-unheard-owner", &four(), &[zone_record()]);
        zone.linked();
        zone.view(OWNER, 1, &[STANDBY, FIRST, SECOND]);
        let running = Running::started(&zone, ID, &SOUND);
        assert_eq!(
            learned_once(&zone, &[FIRST, SECOND], false, LEARNED),
            Ok(())
        );
        let owner = &zone.seats[OWNER];
        let sealed = |seat: &Seat| seat.report().map(|report| report.sequence);
        let before = until("the owner's report", || sealed(owner));
        until("a later seal of the owner's report", || {
            sealed(owner).filter(|sequence| *sequence > before)
        });
        let record = owner.record();
        assert!(
            record.iter().any(|line| line.ends_with(" phase=Serving"))
                && !record.iter().any(|line| line.starts_with("end ")),
            "the owner serves on: {record:?}"
        );
        assert_eq!(owner.children().len(), 1, "the owner's first child runs");
        assert_eq!(learned(&owner.said()), [""; 0]);
        running.stopped();
    });
}

/// A host that loses its peers and its store serves on. The three other hosts are killed and the store
/// directory is taken away under the owner, whose agent then hears nobody and whose syncs fail: its
/// supervisor says once that the zone's records did not read, its child serves with no end in the record,
/// and its report goes on.
#[test]
fn a_host_that_loses_its_peers_and_its_store_serves_on() {
    const ID: &str =
        "bind::supervise::zone_tests::a_host_that_loses_its_peers_and_its_store_serves_on";
    staged(ID, || {
        let zone = Zone::laid("zone-lone-owner", &four(), &[zone_record()]);
        zone.linked();
        let mut running = Running::started(&zone, ID, &SOUND);
        settled(&zone.seats[STANDBY], "Standby");
        for at in [STANDBY, FIRST, SECOND] {
            running.kill(at);
        }
        fs::rename(&zone.store, zone.dir.join("store-gone")).unwrap();
        let owner = &zone.seats[OWNER];
        let unread = |line: &String| line.contains("the zone's records did not read");
        until("the failed sync's line", || {
            owner.said().iter().any(unread).then_some(())
        });
        // Past the silent window's length in the cases' windows, the owner's child still serves.
        std::thread::sleep(QUIET);
        let sealed = |seat: &Seat| seat.report().map(|report| report.sequence);
        let before = until("the owner's report", || sealed(owner));
        until("a later seal of the owner's report", || {
            sealed(owner).filter(|sequence| *sequence > before)
        });
        let (said, record) = (owner.said(), owner.record());
        assert_eq!(
            said.iter().filter(|line| unread(line)).count(),
            1,
            "{said:?}"
        );
        assert!(
            record.iter().any(|line| line.ends_with(" phase=Serving"))
                && !record.iter().any(|line| line.starts_with("end ")),
            "the owner serves on: {record:?}"
        );
        assert_eq!(owner.children().len(), 1, "the owner's first child runs");
        running.stopped();
    });
}

/// What the report file of the host `seat` states of its detector: the peers that hold a suspicion the
/// self-suspicion rule counts, the peers the detector tracks, and the clock's trust. `None` without a report
/// and for a report whose count is unavailable.
fn detector(seat: &Seat) -> Option<(u64, u64, Option<ClockTrust>)> {
    let detector = seat.report()?.host.detector;
    match detector.peers {
        Members::Known { used, limit } => Some((used, limit, detector.clock)),
        Members::Unavailable => None,
    }
}

/// Waits until the report of each host at `hosts` of the cases' zone of four states a detector under a clock
/// it reads `trust` that tracks the hosts the zone's one record names beside the host itself, one for the
/// owner and for the standby and two for each other host: the host's agent took a sync of the zone's
/// records and the listing.
fn tracking(zone: &Zone, hosts: &[usize], trust: ClockTrust) {
    for &at in hosts {
        let tracked = if at == OWNER || at == STANDBY { 1 } else { 2 };
        let mut last = None;
        let reached = inside(LEARNED, "", || {
            last = detector(&zone.seats[at]);
            last.filter(|(_, limit, clock)| *limit == tracked && *clock == Some(trust))
        });
        assert!(
            reached.is_ok(),
            "host {at}'s report states {last:?} of its detector, and not {tracked} tracked under {trust:?}"
        );
    }
}

/// Control: a standby that reads three hosts silent suspects itself and nominates nobody. The zone lists
/// seven hosts, each in a partition of its own, and three of them never run; the store holds a record for
/// each of the three that names it an owner, so every agent tracks them. The owner is killed: the standby's
/// detector counts the three and the owner, the four it tracks, which is above the count at which a host
/// holds its own reading in doubt, and its agent names nobody, whatever the two hosts that run answer. A
/// listing of more hosts does not by itself stop a nomination: the tracked hosts that are silent at one
/// time do.
#[test]
fn a_standby_that_reads_three_listed_hosts_silent_suspects_itself_and_nominates_nobody() {
    const ID: &str = "bind::supervise::zone_tests::a_standby_that_reads_three_listed_hosts_silent_suspects_itself_and_nominates_nobody";
    staged(ID, || {
        let owner = zone_record().owner.get();
        let mut listed = four().to_vec();
        listed.extend([(owner + 700, 5), (owner + 800, 6), (owner + 900, 7)]);
        let mut records = vec![zone_record()];
        for (at, &(silent, _)) in listed[4..].iter().enumerate() {
            records.push(ShardRecord {
                shard: Shard::new(SHARD + 1 + at as u32).unwrap(),
                owner: Host::new(silent).unwrap(),
                standby: None,
                ..zone_record()
            });
        }
        let zone = Zone::laid("zone-self-suspect", &listed, &records);
        zone.linked();
        let mut running = Running::started(&zone, ID, &SOUND);
        settled(&zone.seats[STANDBY], "Standby");
        running.kill(OWNER);
        until("the standby's count of silent peers", || {
            let (silent, tracked, _) = detector(&zone.seats[STANDBY])?;
            (silent == 4 && tracked == 4).then_some(())
        });
        assert_eq!(nobody_nominated(&zone), Ok(()));
        running.stopped();
    });
}

/// One host line of a peers file as a person would write it: the host `n` in `partition` under `state`, at
/// the address `10.0.0.n:7400`, with a heartbeat key of 32 bytes `0x10 + n` and a probe key of 32 bytes
/// `0x80 + n`.
fn host_line(n: u64, partition: u32, state: &str) -> String {
    let (heartbeat, probe) = (key_digits(0x10 + n as u8), key_digits(0x80 + n as u8));
    format!("host.{n}=i-0{n:016x};{partition};0;{state};10.0.0.{n}:7400;{heartbeat};{probe}")
}

/// The 64 digits of a key whose 32 bytes are `byte`.
fn key_digits(byte: u8) -> String {
    format!("{byte:02x}").repeat(32)
}

/// The text of a peers file at version 7 for zone 1 with `lines` as its host lines.
fn peers_text(lines: &[String]) -> String {
    format!("format=1\nversion=7\nzone=1\n{}\n", lines.join("\n"))
}

/// The listing a peers file of the hosts `(number, partition)` of `placed`, all active, gives the host
/// `own`.
fn listing(placed: &[(u64, u32)], own: u64) -> Result<Peers, Unadmitted> {
    let lines: Vec<String> = (placed.iter())
        .map(|&(n, partition)| host_line(n, partition, "active"))
        .collect();
    Peers::parse(peers_text(&lines).as_bytes(), Host::new(own).unwrap())
}

/// A peers file in the form of the directory's host projection: a file written by hand, with four hosts in
/// four partitions, gives each host's placement, state and address and its heartbeat key and probe key, at
/// the file's version. Nothing the listing or one of its peers prints holds a digit of a key.
#[test]
fn a_peers_file_states_each_host_s_placement_address_and_two_keys_and_prints_no_key() {
    let lines = [
        host_line(1, 1, "active"),
        host_line(2, 2, "draining"),
        host_line(3, 3, "active"),
        host_line(4, 4, "active"),
    ];
    let peers = Peers::parse(peers_text(&lines).as_bytes(), Host::new(1).unwrap()).unwrap();
    let directory = peers.directory();
    assert_eq!((directory.version(), directory.zone()), (7, ZoneNumber(1)));
    let placed: Vec<(u64, u32, DirectoryState)> = (directory.hosts().iter())
        .map(|entry| (entry.host.get(), entry.placement.partition.0, entry.state))
        .collect();
    let (active, draining) = (DirectoryState::Active, DirectoryState::Draining);
    assert_eq!(
        placed,
        [
            (1, 1, active),
            (2, 2, draining),
            (3, 3, active),
            (4, 4, active)
        ]
    );
    for n in 1..=4_u8 {
        let host = Host::new(u64::from(n)).unwrap();
        let address = SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, n), 7_400);
        assert_eq!(peers.address(host), Some(address));
        let keys = directory.keys();
        assert_eq!(keys.heartbeat(host).map(|key| key.0), Some([0x10 + n; 32]));
        assert_eq!(keys.probe(host).map(|key| key.0), Some([0x80 + n; 32]));
    }
    assert_eq!(peers.address(Host::new(5).unwrap()), None);
    let printed = format!("{peers:?}");
    for n in 1..=4_u8 {
        for digits in [key_digits(0x10 + n), key_digits(0x80 + n)] {
            assert!(
                !printed.contains(&digits[..8]),
                "a key's digits in {printed}"
            );
        }
    }
}

/// A peers file is taken whole or refused whole (WHOLE-OR-NOT), and a refusal names a line or a field and
/// holds no byte of the file (KEYS-UNSAID). Each row changes one thing of a file that reads: its first line,
/// a line of no key, a repeated key, a missing one, a value outside its type, a host with a field too few, a
/// key of 63 digits, a key in capitals, a key that two hosts share and a host that is listed twice, which
/// the directory refuses.
#[test]
fn a_peers_file_with_one_line_out_of_its_form_is_refused_whole_by_that_line() {
    let four: Vec<String> = (1..=4).map(|n| host_line(n, n as u32, "active")).collect();
    let own = Host::new(1).unwrap();
    let whole = peers_text(&four);
    assert!(Peers::parse(whole.as_bytes(), own).is_ok());
    let short = host_line(4, 4, "active").replacen(";0;", ";", 1);
    let cut = {
        let line = host_line(4, 4, "active");
        line[..line.len() - 1].to_owned()
    };
    let shared = host_line(4, 4, "active").replace(&key_digits(0x84), &key_digits(0x83));
    let rows: [(String, Unadmitted); 10] = [
        (
            whole.replacen("format=1", "format=2", 1),
            Unadmitted::Format,
        ),
        (whole.replacen("zone=1", "report=1", 1), Unadmitted::Line(3)),
        (
            whole.replacen("zone=1", "version=7", 1),
            Unadmitted::Repeated(3),
        ),
        (
            whole.replacen("version=7\n", "", 1),
            Unadmitted::Missing("version"),
        ),
        (
            whole.replacen("version=7", "version=07", 1),
            Unadmitted::Value(2),
        ),
        (whole.replace(&four[3], &short), Unadmitted::Value(7)),
        (whole.replace(&four[3], &cut), Unadmitted::Value(7)),
        (
            whole.replace(&key_digits(0x14), &"1A".repeat(32)),
            Unadmitted::Value(7),
        ),
        (
            whole.replace(&four[3], &shared),
            Unadmitted::Listing(DirectoryRefusal::SharedKey(Host::new(4).unwrap())),
        ),
        (
            format!("{whole}{}\n", four[3]),
            Unadmitted::Listing(DirectoryRefusal::DuplicateHost(Host::new(4).unwrap())),
        ),
    ];
    for (text, refusal) in rows {
        let refused = Peers::parse(text.as_bytes(), own).map(|_| ());
        assert_eq!(refused, Err(refusal.clone()), "{refusal:?}");
        let said = format!("{refusal:?}");
        assert!(!said.contains("1414") && !said.contains("8484"), "{said}");
    }
}

/// PREMISE-OF-ONE and BELOW-SAID, each listing worked by hand. Three hosts in three partitions: for the host
/// 1, the only possible prober of host 2 is host 3, one partition, so the listing is refused for host 2. Four
/// hosts in four partitions: each other host has two probers in two partitions, so the listing is admitted,
/// and it stands below a zone's partitions, which want two hosts in each of four. With the fourth host
/// retired the listing is the one of three again. Eight hosts, two in each of four partitions, and nine,
/// three in each of three, stand at a zone's partitions; six, two in each of three, are admitted below them.
/// A draining host is a possible prober as an active one is, and a retired host is none.
#[test]
fn a_listing_is_refused_below_the_premise_of_one_nomination_and_said_below_a_zone_s_partitions() {
    let below = |placed: &[(u64, u32)]| listing(placed, 1).map(|peers| peers.below());
    let second = Host::new(2).unwrap();
    assert_eq!(
        below(&[(1, 1), (2, 2), (3, 3)]),
        Err(Unadmitted::Premise(second))
    );
    assert_eq!(below(&[(1, 1), (2, 2), (3, 3), (4, 4)]), Ok(true));
    let eight: Vec<(u64, u32)> = (1..=8).map(|n| (n, (n as u32).div_ceil(2))).collect();
    assert_eq!(below(&eight), Ok(false));
    let nine: Vec<(u64, u32)> = (1..=9).map(|n| (n, (n as u32).div_ceil(3))).collect();
    assert_eq!(below(&nine), Ok(false));
    let six: Vec<(u64, u32)> = (1..=6).map(|n| (n, (n as u32).div_ceil(2))).collect();
    assert_eq!(below(&six), Ok(true));
    // Two hosts in one partition and one in another: host 2 shares the reader's partition, and its probers
    // outside it stand in one partition.
    assert_eq!(
        below(&[(1, 1), (2, 1), (3, 2)]),
        Err(Unadmitted::Premise(second))
    );
    let retired = [
        host_line(1, 1, "active"),
        host_line(2, 2, "active"),
        host_line(3, 3, "active"),
        host_line(4, 4, "retired"),
    ];
    let refused = Peers::parse(peers_text(&retired).as_bytes(), Host::new(1).unwrap());
    assert_eq!(refused.map(|_| ()), Err(Unadmitted::Premise(second)));
    // Two draining hosts are possible probers as two active ones are: the listing of four is admitted with
    // the third and the fourth draining, and refused with them retired, for the first host it fails for.
    let voters = |state: &str| {
        let lines = [
            host_line(1, 1, "active"),
            host_line(2, 2, "active"),
            host_line(3, 3, state),
            host_line(4, 4, state),
        ];
        let listed = Peers::parse(peers_text(&lines).as_bytes(), Host::new(1).unwrap());
        listed.map(|peers| peers.below())
    };
    assert_eq!(voters("draining"), Ok(true));
    assert_eq!(voters("retired"), Err(Unadmitted::Premise(second)));
}

/// The private mode and the owner of a file of a state directory.
fn mode_of(path: &Path) -> u32 {
    fs::metadata(path).unwrap().mode() & 0o7777
}

/// The peers file a host makes (`made`): its own line comes from its state directory's key and assignment,
/// and every other host's from that host's own entry file, so no person types a key. Each of four hosts
/// first makes its entry alone, then its peers file from the three other entries. The first host's file
/// then lists the four, each other host under the two keys that derive from that host's own key, and holds
/// no digit of a host key; both files are the owner's alone. An entry file that holds two lines is
/// refused, and the peers file stands as the earlier making left it.
#[test]
fn a_host_makes_its_peers_file_from_its_own_key_and_the_other_hosts_entry_files() {
    let zone = Zone::laid("zone-made", &four(), &[]);
    let own = |seat: &Seat| Own {
        host: seat.host,
        partition: Partition(seat.partition),
        address: seat.address,
    };
    let state = |seat: &Seat| seat.dir.join("state");
    for seat in &zone.seats {
        let lock = OwnerLock::acquire(&state(seat)).unwrap();
        let listed = made(&lock, own(seat), (1, ZoneNumber(1)), &[]).unwrap();
        assert_eq!(listed, [seat.host]);
    }
    let first = &zone.seats[0];
    let entries: Vec<PathBuf> = (zone.seats[1..].iter())
        .map(|seat| state(seat).join(ENTRY_NAME))
        .collect();
    let entries: Vec<&Path> = entries.iter().map(PathBuf::as_path).collect();
    let lock = OwnerLock::acquire(&state(first)).unwrap();
    let listed = made(&lock, own(first), (2, ZoneNumber(1)), &entries).unwrap();
    let mut hosts: Vec<Host> = zone.seats.iter().map(|seat| seat.host).collect();
    hosts.sort_unstable();
    assert_eq!(listed, hosts);
    let peers = Peers::read(lock.directory(), first.host).unwrap();
    assert_eq!(peers.directory().version(), 2);
    for seat in &zone.seats {
        let keys = peers.directory().keys();
        let (heartbeat, probe) = (BeatKey::derive(&seat.key), ProbeKey::derive(&seat.key));
        assert_eq!(
            keys.heartbeat(seat.host).map(|key| key.0),
            Some(heartbeat.0)
        );
        assert_eq!(keys.probe(seat.host).map(|key| key.0), Some(probe.0));
        assert_eq!(peers.address(seat.host), Some(seat.address));
    }
    for name in [PEERS_NAME, ENTRY_NAME] {
        let path = state(first).join(name);
        assert_eq!(mode_of(&path), 0o600, "{name}");
        let text = fs::read_to_string(&path).unwrap();
        for seat in &zone.seats {
            let digits = super::super::wc::hex(seat.key);
            assert!(!text.contains(&digits), "{name} holds a host key");
        }
    }
    let twice = zone.dir.join("twice.entry");
    let entry = fs::read_to_string(entries[0]).unwrap();
    private(&twice, format!("{entry}{entry}").as_bytes());
    let refused = made(&lock, own(first), (3, ZoneNumber(1)), &[&twice]);
    assert!(
        matches!(refused, Err(Unmade::Entry(0, Unadmitted::Entry))),
        "{refused:?}"
    );
    let peers = Peers::read(lock.directory(), first.host).unwrap();
    assert_eq!(peers.directory().version(), 2);
}

/// BOUNDED-TAKE: a datagram of a probe message's length is handed on as a probe message, one of the longest
/// heartbeat's length as a heartbeat, and one a byte longer is dropped. One take makes 256 reads at the
/// most, whatever stands in the socket: over a socket in which a datagram always stands it ends at that
/// count.
#[test]
fn a_take_of_the_port_reads_a_bounded_count_of_datagrams_and_drops_one_longer_than_a_heartbeat() {
    let [high, low] = (std::process::id() as u16).to_be_bytes();
    let address = SocketAddrV4::new(Ipv4Addr::new(127, high, low, 250), PORT);
    let mut port = Port::bind(address).unwrap();
    let sender = UdpSocket::bind(SocketAddrV4::new(*address.ip(), 0)).unwrap();
    let send = |len: usize| assert_eq!(sender.send_to(&vec![7; len], address).unwrap(), len);
    send(probe::LEN);
    send(beat::MAX_LEN);
    send(beat::MAX_LEN + 1);
    send(beat::HEADER_LEN + 32);
    let arrived = until("the four datagrams", || {
        Some(port.take()).filter(|arrived| !arrived.is_empty())
    });
    assert_eq!(arrived.probes, [[7; probe::LEN]]);
    let lengths: Vec<usize> = arrived.heartbeats.iter().map(Vec::len).collect();
    assert_eq!(lengths, [beat::MAX_LEN, beat::HEADER_LEN + 32]);
    assert!(port.take().is_empty());
    // A socket in which a datagram always stands: the take ends at its bound.
    let mut reads = 0;
    let mut buffer = Box::new([0; beat::MAX_LEN + 1]);
    let always = |_: &mut [u8]| {
        reads += 1;
        Ok::<usize, io::Error>(1)
    };
    let bounded = taken(always, &mut buffer);
    assert_eq!((reads, bounded.heartbeats.len()), (256, 256));
    assert_eq!(TAKES, 256);
}

/// A reader of the zone's records that a case scripts: each read takes the next answer of the list and waits
/// while the gate is shut.
struct Scripted {
    answers: std::collections::VecDeque<io::Result<Vec<ShardRecord>>>,
    shut: std::sync::Arc<AtomicBool>,
}

impl ZoneRecords for Scripted {
    fn read(&mut self) -> io::Result<Vec<ShardRecord>> {
        while self.shut.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let last = || Err(io::Error::from(io::ErrorKind::UnexpectedEof));
        self.answers.pop_front().unwrap_or_else(last)
    }
}

/// The syncs' worker (OFF-LOOP, LATEST-WHOLE). While a read of the zone's records does not return, a take
/// returns at once with nothing. A read that fails is a reading that is no sync, with the failure's class.
/// The read behind it gives the records with the peers file's listing, and a peers file that is then
/// replaced by one the loader refuses gives a reading that is no sync again.
#[test]
fn a_read_of_the_zone_s_records_that_stalls_or_fails_hands_the_loop_no_sync() {
    let zone = Zone::laid("zone-syncs", &four(), &[]);
    zone.linked();
    let seat = &zone.seats[FIRST];
    let state = HeldDirectory::open(&seat.dir.join("state")).unwrap();
    let shut = std::sync::Arc::new(AtomicBool::new(true));
    let denied = || Err(io::Error::from(io::ErrorKind::PermissionDenied));
    let scripted = Scripted {
        answers: [denied(), Ok(vec![zone_record()])].into(),
        shut: std::sync::Arc::clone(&shut),
    };
    let period = Duration::from_millis(20);
    let syncs = Syncs::start(
        state.try_clone().unwrap(),
        seat.host,
        Box::new(scripted),
        period,
    );
    let syncs = syncs.unwrap();
    let asked = Instant::now();
    for _ in 0..50 {
        assert!(syncs.take().is_none(), "a stalled read hands nothing");
    }
    assert!(
        asked.elapsed() < Duration::from_secs(1),
        "a take waits for no read"
    );
    shut.store(false, Ordering::Release);
    let first = until("the failed read", || syncs.take());
    let failed = first.map(|_| ()).map_err(|unsynced| unsynced.to_string());
    assert_eq!(
        failed,
        Err("the zone's records did not read: permission denied".to_owned())
    );
    let sync = until("the read behind it", || syncs.take().and_then(Result::ok));
    assert_eq!(sync.records, [zone_record()]);
    assert_eq!(sync.peers.address(seat.host), Some(seat.address));
    fs::write(seat.dir.join("state").join(PEERS_NAME), b"format=2\n").unwrap();
    let refused = until("the refused peers file", || {
        syncs.take().and_then(Result::err)
    });
    assert_eq!(refused.to_string(), "the peers file is refused: Format");
}

/// A supervision of the host `seat` that starts no child, under `link` where one is given: the words of a
/// start are never asked for.
fn unstarted(seat: &Seat, link: Option<&ZoneLink>) -> Result<Stopped, Failed> {
    let words = |_: Incarnation, _: Option<Ended>, _: bool, _: RawFd| -> Vec<std::ffi::OsString> {
        panic!("a supervision that is turned down at its start starts no child")
    };
    supervise(Supervision {
        state: &seat.dir.join("state"),
        volume: volume_id(),
        instance: InstanceId::new(&seat.instance).unwrap(),
        program: Program {
            path: Path::new("/bin/sh"),
            words: &words,
            exited: &exited,
        },
        policy: policy(),
        time: &Source::INITIAL,
        cell: &StatusCell::default(),
        ranges: &[],
        stop: &AtomicBool::new(true),
        err: &mut io::sink(),
        zone: link.map(|link| Linked {
            link,
            clock: None,
            records: Box::new(StoreDirectory::of(link)),
        }),
    })
}

/// LINK-KEPT-OR-NO-START: a supervision that states a zone link and cannot keep it starts no child and ends
/// with the step that failed. Over one host's state directory: with no peers file; with a peers file that
/// lists no host of the setting's number; with a setting whose port is another than the one the file states
/// for the host; and with the host's address held by another socket. And over the standby's, with a peers
/// file that lists one of the two other hosts retired: a retired host's vote does not count, so the
/// standby could gather no quorum on its owner's loss.
#[test]
fn a_supervision_whose_zone_link_is_not_kept_starts_no_child_and_names_the_step() {
    const ID: &str = "bind::supervise::zone_tests::a_supervision_whose_zone_link_is_not_kept_starts_no_child_and_names_the_step";
    exact_child::run(ID, CHILD_DEADLINE, || {
        let zone = Zone::laid("zone-unlinked", &four(), &[zone_record()]);
        let seat = &zone.seats[FIRST];
        let link = link_of(seat.host, &zone.store);
        let absent = unstarted(seat, Some(&link));
        assert!(
            matches!(
                absent,
                Err(Failed::Unlinked(Unlinked::Peers(Unadmitted::File(_))))
            ),
            "{absent:?}"
        );
        zone.linked();
        let stranger = Host::new(seat.host.get() + 7).unwrap();
        let unlisted = unstarted(seat, Some(&link_of(stranger, &zone.store)));
        assert!(
            matches!(unlisted, Err(Failed::Unlinked(Unlinked::Absent(host))) if host == stranger),
            "{unlisted:?}"
        );
        let stated = Stated {
            host: seat.host,
            port: PORT + 1,
            store: zone.store.clone(),
            window_us: WINDOW_US,
            jitter_us: JITTER_US,
            suspicion: SUSPICION,
            sync_us: SYNC_US,
            silent_us: SILENT_US,
            clock_error_us: 0,
        };
        let other = unstarted(seat, Some(&ZoneLink::new(stated).unwrap()));
        assert!(
            matches!(other, Err(Failed::Unlinked(Unlinked::Listed(address))) if address == seat.address),
            "{other:?}"
        );
        let holder = UdpSocket::bind(seat.address).unwrap();
        let held = unstarted(seat, Some(&link));
        assert!(
            matches!(&held, Err(Failed::Unlinked(Unlinked::Port(address, error)))
                if *address == seat.address && error.kind() == io::ErrorKind::AddrInUse),
            "{held:?}"
        );
        drop(holder);
        // A retired host is no possible prober: with the second of the two other hosts retired, the owner's
        // probers stand in one partition for the standby, and the standby's start ends. The maker writes no
        // such file for the standby, so the case carries over the one it writes for the retired host.
        let mut zone = zone;
        zone.seats[SECOND].state = DirectoryState::Retired;
        zone.view(SECOND, 2, &[]);
        let listing = |at: usize| zone.seats[at].dir.join("state").join(PEERS_NAME);
        fs::copy(listing(SECOND), listing(STANDBY)).unwrap();
        let standby = &zone.seats[STANDBY];
        let unvoted = unstarted(standby, Some(&link_of(standby.host, &zone.store)));
        let owner = zone.seats[OWNER].host;
        assert!(
            matches!(
                unvoted,
                Err(Failed::Unlinked(Unlinked::Peers(Unadmitted::Premise(host)))) if host == owner
            ),
            "{unvoted:?}"
        );
        let seat = &zone.seats[FIRST];
        assert_eq!(seat.children(), [0; 0], "no child was started");
        assert_eq!(standby.children(), [0; 0], "no child was started");
    });
}

/// One call of the agent alone over the state directory of `seat` and the store of `zone`, which writes its
/// lines to the host's `said` file and ends once `stop` reads set.
fn alone(zone: &Zone, seat: &Seat, stop: &AtomicBool) -> Result<(), Failed> {
    let link = link_of(seat.host, &zone.store);
    let mut said = fs::OpenOptions::new();
    said.create(true).append(true);
    let mut err = Appended(said.open(seat.dir.join("said")).unwrap());
    agent_alone(Alone {
        state: &seat.dir.join("state"),
        volume: volume_id(),
        instance: InstanceId::new(&seat.instance).unwrap(),
        time: &Source::INITIAL,
        zone: Linked {
            link: &link,
            clock: clock_of("trusted"),
            records: Box::new(StoreDirectory::of(&link)),
        },
        stop,
        err: &mut err,
    })
}

/// The agent of a host alone (`alone`): a listed host that no shard record names runs its agent with no
/// owner. Its first line says that it runs alone and opens no device. While it runs it holds the supervisor's
/// lock and the owner lock of its state directory: an owner's read of the directory, a supervisor's start
/// over it and a second call of the agent alone are each turned down, and no child is started. It installs no
/// report. Behind its stop the owner's read passes again.
#[test]
fn a_host_s_agent_alone_holds_its_two_locks_to_its_end_and_says_that_it_opens_no_device() {
    const ID: &str = "bind::supervise::zone_tests::a_host_s_agent_alone_holds_its_two_locks_to_its_end_and_says_that_it_opens_no_device";
    exact_child::run(ID, CHILD_DEADLINE, || {
        let zone = Zone::laid("zone-alone", &four(), &[zone_record()]);
        zone.linked();
        let seat = &zone.seats[FIRST];
        let state = seat.dir.join("state");
        let held = HeldDirectory::open(&state).unwrap();
        let read = || {
            let named = (InstanceId::new(&seat.instance).unwrap(), volume_id());
            super::keyed::read(&held, &state, named).map(|_| ())
        };
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let running = scope.spawn(|| alone(&zone, seat, &stop));
            until("the agent's link in force", || {
                let said = seat.said();
                (said.iter().any(|line| line.contains("zone link in force"))).then_some(())
            });
            assert_eq!(read(), Err(super::keyed::Refused::Lock));
            let beside = unstarted(seat, None);
            assert!(matches!(beside, Err(Failed::Supervised)), "{beside:?}");
            let again = alone(&zone, seat, &AtomicBool::new(true));
            assert!(matches!(again, Err(Failed::Supervised)), "{again:?}");
            stop.store(true, Ordering::Release);
            let ended = running.join().expect("the agent's thread");
            assert!(matches!(ended, Ok(())), "{ended:?}");
        });
        let first = format!(
            "kestrike-owner: agent: alone: host={} partition={} reads the peers file of {} and the zone's \
             records in {}, opens no device and starts no process",
            seat.host.get(),
            seat.partition,
            state.display(),
            zone.store.display(),
        );
        assert_eq!(seat.said().first(), Some(&first));
        assert!(
            !state.join(REPORT_NAME).exists(),
            "a host alone installs no report"
        );
        assert_eq!(read(), Ok(()));
    });
}

/// VOTER-NOT-OWNER: a host that a shard record names as owner or as standby runs no agent alone, and neither
/// does a host whose zone's records do not read. Each call ends ahead of its port's bind and says nothing.
#[test]
fn a_host_that_a_shard_record_names_or_whose_records_do_not_read_runs_no_agent_alone() {
    const ID: &str = "bind::supervise::zone_tests::a_host_that_a_shard_record_names_or_whose_records_do_not_read_runs_no_agent_alone";
    exact_child::run(ID, CHILD_DEADLINE, || {
        let zone = Zone::laid("zone-alone-named", &four(), &[zone_record()]);
        zone.linked();
        let shard = zone_record().shard;
        for at in [OWNER, STANDBY] {
            let named = alone(&zone, &zone.seats[at], &AtomicBool::new(true));
            assert!(
                matches!(named, Err(Failed::Unlinked(Unlinked::Named(of))) if of == shard),
                "host {at}: {named:?}"
            );
        }
        fs::rename(&zone.store, zone.dir.join("store-gone")).unwrap();
        let unread = alone(&zone, &zone.seats[FIRST], &AtomicBool::new(true));
        assert!(
            matches!(
                unread,
                Err(Failed::Unlinked(Unlinked::Records(io::ErrorKind::NotFound)))
            ),
            "{unread:?}"
        );
        for at in [OWNER, STANDBY, FIRST] {
            assert_eq!(zone.seats[at].said(), [""; 0], "host {at} said nothing");
            let bound = UdpSocket::bind(zone.seats[at].address);
            assert!(bound.is_ok(), "host {at} bound no port: {bound:?}");
        }
    });
}

/// Control: a standby whose agent is handed no heartbeat, no probe message and no sync, as the agent of a
/// supervision with no link is, learns no loss. The case with real programs runs with that agent planted at
/// the standby, and its judge names what is missing.
#[test]
fn control_a_standby_s_agent_that_is_handed_nothing_of_its_zone_fails_the_judge_of_the_loss_learned()
 {
    const ID: &str = "bind::supervise::zone_tests::control_a_standby_s_agent_that_is_handed_nothing_of_its_zone_fails_the_judge_of_the_loss_learned";
    staged(ID, || {
        let zone = Zone::laid("zone-control-nothing", &four(), &[zone_record()]);
        zone.linked();
        let mut hosts = SOUND;
        hosts[STANDBY].2 = "trusted+hears-nothing";
        let mut running = Running::started(&zone, ID, &hosts);
        settled(&zone.seats[STANDBY], "Standby");
        running.kill(OWNER);
        let judged = learned_once(&zone, &[FIRST, SECOND], true, QUIET);
        let missing = "the standby's supervisor said no loss learned";
        assert_eq!(judged, Err(missing.to_owned()));
        running.stopped();
    });
}

/// Control: a supervisor that says the loss learned at each send of its nomination, and not at the first
/// alone, fails the judge's count of lines: the nomination is sent again each window, and a line stands
/// for each send.
#[test]
fn control_a_supervisor_that_says_the_loss_learned_at_each_send_fails_the_judge_s_count_of_one_line()
 {
    const ID: &str = "bind::supervise::zone_tests::control_a_supervisor_that_says_the_loss_learned_at_each_send_fails_the_judge_s_count_of_one_line";
    staged(ID, || {
        let zone = Zone::laid("zone-control-each-send", &four(), &[zone_record()]);
        zone.linked();
        let mut hosts = SOUND;
        hosts[STANDBY].2 = "trusted+says-each-send";
        let mut running = Running::started(&zone, ID, &hosts);
        settled(&zone.seats[STANDBY], "Standby");
        running.kill(OWNER);
        let judged = learned_once(&zone, &[FIRST, SECOND], true, LEARNED);
        let counted = " lines for one nomination";
        assert!(
            matches!(&judged, Err(said) if said.ends_with(counted)),
            "{judged:?}"
        );
        running.stopped();
    });
}

/// The votes of two draining hosts count as those of two active ones. Every peers file of the zone lists the
/// two hosts that own nothing and stand by for nothing as draining: such a host votes as a witness of the
/// owner's silence and holds nothing. The owner's supervisor and its child are killed, and the standby's
/// agent learns the loss once, on the votes of the two draining hosts from their two partitions, and its
/// child's takeover stops at its fence check. A listing that took a draining host for no prober would end
/// the standby's start, and an agent that asked no draining host would name nobody.
#[test]
fn the_votes_of_two_draining_hosts_count_and_the_standby_s_agent_nominates_a_killed_owner_on_them()
{
    const ID: &str = "bind::supervise::zone_tests::the_votes_of_two_draining_hosts_count_and_the_standby_s_agent_nominates_a_killed_owner_on_them";
    staged(ID, || {
        let mut zone = Zone::laid("zone-draining-voters", &four(), &[zone_record()]);
        for at in [FIRST, SECOND] {
            zone.seats[at].state = DirectoryState::Draining;
        }
        zone.linked();
        let mut running = Running::started(&zone, ID, &SOUND);
        settled(&zone.seats[STANDBY], "Standby");
        running.kill(OWNER);
        assert_eq!(learned_once(&zone, &[FIRST, SECOND], true, LEARNED), Ok(()));
        running.stopped();
    });
}

/// Control: a standby that is left one voter nominates nobody. The first of the two other hosts is killed,
/// as a voter whose agent ends while a standby counts on it, and then the owner. The standby reads its owner
/// silent and the one host that is left votes DEAD from one partition, which is no quorum: nobody is named,
/// and the shard waits.
#[test]
fn a_standby_that_is_left_one_voter_nominates_nobody() {
    const ID: &str =
        "bind::supervise::zone_tests::a_standby_that_is_left_one_voter_nominates_nobody";
    staged(ID, || {
        let zone = Zone::laid("zone-one-voter", &four(), &[zone_record()]);
        zone.linked();
        let mut running = Running::started(&zone, ID, &SOUND);
        settled(&zone.seats[STANDBY], "Standby");
        running.kill(FIRST);
        running.kill(OWNER);
        until("the standby's count of its one silent peer", || {
            let read = detector(&zone.seats[STANDBY])?;
            (read == (1, 1, Some(ClockTrust::Trusted))).then_some(())
        });
        assert_eq!(nobody_nominated(&zone), Ok(()));
        running.stopped();
    });
}

/// Control: a store that answers the standby and not its probers leaves the standby without votes. The two
/// other hosts' settings name a store directory that does not stand: each says once that the zone's records
/// did not read, is handed no sync and tracks nobody, so it answers no request about the owner. The owner is
/// killed, the standby reads it silent, no vote comes, and nobody is nominated.
#[test]
fn a_store_that_the_probers_cannot_read_leaves_the_standby_without_votes_and_nobody_is_nominated() {
    const ID: &str = "bind::supervise::zone_tests::a_store_that_the_probers_cannot_read_leaves_the_standby_without_votes_and_nobody_is_nominated";
    staged(ID, || {
        let mut zone = Zone::laid("zone-unread-store", &four(), &[zone_record()]);
        for at in [FIRST, SECOND] {
            zone.seats[at].store = Some(zone.dir.join("no-store"));
        }
        zone.linked();
        let mut running = Running::started(&zone, ID, &SOUND);
        settled(&zone.seats[STANDBY], "Standby");
        let unread = |line: &String| line.contains("the zone's records did not read");
        for at in [FIRST, SECOND] {
            until("the prober's line of its failed sync", || {
                zone.seats[at].said().iter().any(unread).then_some(())
            });
        }
        running.kill(OWNER);
        until("the standby's count of its one silent peer", || {
            let read = detector(&zone.seats[STANDBY])?;
            (read == (1, 1, Some(ClockTrust::Trusted))).then_some(())
        });
        assert_eq!(nobody_nominated(&zone), Ok(()));
        for at in [FIRST, SECOND] {
            let said = zone.seats[at].said();
            assert_eq!(
                said.iter().filter(|line| unread(line)).count(),
                1,
                "{said:?}"
            );
        }
        running.stopped();
    });
}
