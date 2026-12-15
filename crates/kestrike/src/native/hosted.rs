//! The steps of the program `kestrike-client`: one start of a hosted
//! client's dataplane, held until the service manager's stop, and the
//! records a host exercise reads to show that a stop and a failed start
//! leave every hugepage free.
//!
//! Invariants owned by this module:
//!
//! - WORDS: every input is a word of the command line. The one variable the
//!   program reads is the service manager's notify socket, which its `main`
//!   hands to [`run_client`].
//! - COUNTS: a start reads the free hugepages of each page size three
//!   times: ahead of its first stage (first), with everything it acquired
//!   still held (second: at ready for a start that came up, where the
//!   release begins for one that failed), and behind the release (third).
//! - STATUS: `serve` ends at 0 only where it reported ready, the release
//!   ran to its end, the third count equals the first and the second is
//!   lower. `start-fail` ends at 0 only where the start failed at the
//!   stations stage with the same three facts of its release and counts.
//!   `stop` ends at 0 only where its words ended at 0 and the end record
//!   reads a `serve` that ended so. `check` prints `ok` true only where the
//!   host's count equals the recorded first count and the end record reads
//!   a complete release.
//! - RECORDS: a start removes the state directory's `ready` and `end`
//!   records ahead of its first count, so a record a later step reads is
//!   that start's. A record is staged under another name and renamed into
//!   place.
//! - SIGNAL: a start holds SIGTERM through [`Serving`] from ahead of its
//!   first stage until its release ended, so the service manager's stop
//!   ends the body and the one release path runs.
//!
//! The start runs [`bringup::run`](super::bringup::run) over the native
//! stages with a parking supervisor and builds no client: its body reports
//! ready and waits. The cases run the same steps over scripted stages and a
//! scripted count reader.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::ffi::{OsStr, OsString};
use std::fmt::Display;
use std::io::Write;
use std::net::Ipv4Addr;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::bringup::{
    CallerStage, DataplaneConfig, Ended, Native, Returned, Stage, Stages, StartError, run as start,
};
use super::dma::DmaPolicy;
use super::registration::{ArenaRegistration, DeviceStopped, Unregistered};
use super::watchdog::Supervisor;
use crate::bind::{MAPPINGS_NAME, Mappings, OwnerLock};
use crate::net::serving::Serving;
use crate::storage::device::connect::Park;
use crate::storage::{
    BufferArena, BufferConfig, EngineBudget, HugepageSize, LinuxPlatform, NodeMask, Platform,
    PoolKind, PoolSpec,
};

/// The usage line of every refused command line.
pub const USAGE: &str = "usage: kestrike-client serve|start-fail --state <dir> --mappings <state dir>/mappings --peer <IPv4>:<port>... --pool <kind>:<count>x<bytes>... --page 2M|1G --node <n> --reserve <buffers> --descriptors <count> --batch <datagrams> --port <UDP port> --hugepage-dir <dir> --recovery-ms <n> --teardown-ms <n> --no-iommu allowed|refused\n       kestrike-client stop --state <dir> -- <words>\n       kestrike-client check --state <dir>";

/// The kernel's directory of hugepage pools, one entry for each page size.
const HUGEPAGES: &str = "/sys/kernel/mm/hugepages";
/// The record a `serve` publishes when it reports ready.
const READY: &str = "ready";
/// The record a start publishes behind its release.
const END: &str = "end";
/// The record format both records open with.
const FORMAT: &str = "1";

/// The words a start takes.
const START_WORDS: [&str; 14] = [
    "--state",
    "--mappings",
    "--peer",
    "--pool",
    "--page",
    "--node",
    "--reserve",
    "--descriptors",
    "--batch",
    "--port",
    "--hugepage-dir",
    "--recovery-ms",
    "--teardown-ms",
    "--no-iommu",
];

/// The pool kinds by the names `--pool` takes.
const KINDS: [(&str, PoolKind); 6] = [
    ("read-response", PoolKind::ReadResponse),
    ("receive-write", PoolKind::ReceiveWrite),
    ("maintenance", PoolKind::Maintenance),
    ("packet-receive", PoolKind::PacketReceive),
    ("packet-header", PoolKind::PacketHeader),
    ("reservation", PoolKind::Reservation),
];

/// One step of the program, by its first word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Serve(Start),
    /// A start that names a peer with no recorded next hop.
    StartFail(Start),
    /// The service manager's stop of the unit, as `words`, for the client `state` addresses.
    Stop {
        state: PathBuf,
        words: Vec<OsString>,
    },
    Check {
        state: PathBuf,
    },
}

/// What a start's words give: the client's state directory, the mappings
/// file and every field of the dataplane's configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    pub state: PathBuf,
    /// The `mappings` file of the state directory `kestrike-bind` wrote.
    pub mappings: PathBuf,
    pub peers: Vec<(Ipv4Addr, u16)>,
    pub pools: Vec<PoolSpec>,
    pub page: HugepageSize,
    pub nodes: NodeMask,
    pub reserve: u32,
    pub descriptors: u32,
    pub batch: usize,
    pub port: u16,
    pub hugepage_dir: PathBuf,
    pub recovery: Duration,
    pub teardown: Duration,
    pub dma: DmaPolicy,
}

impl Start {
    /// The dataplane's configuration. The receive ring's bound is the count
    /// of the packet receive pool, zero where the words name none.
    pub fn config(&self) -> DataplaneConfig<'_> {
        let receive = |pool: &&PoolSpec| pool.kind == PoolKind::PacketReceive;
        DataplaneConfig {
            arena: BufferConfig {
                hugepage: self.page,
                nodes: self.nodes,
                pools: &self.pools,
            },
            receive: self.pools.iter().find(receive).map_or(0, |pool| pool.count),
            reserve: self.reserve,
            descriptors: self.descriptors,
            batch: self.batch,
            port: self.port,
            hugepage_dir: &self.hugepage_dir,
            dma: self.dma,
            recovery: self.recovery,
            teardown: self.teardown,
            peers: &self.peers,
        }
    }
}

/// The words behind a step's name: each option with its value, in order,
/// and the words behind `--`.
struct Words {
    options: Vec<(String, OsString)>,
    rest: Option<Vec<OsString>>,
}

impl Words {
    /// Reads `args` as options of `known` names, each with one value, up to an optional `--`.
    fn read(mut args: impl Iterator<Item = OsString>, known: &[&str]) -> Result<Self, String> {
        let mut options = Vec::new();
        while let Some(name) = args.next() {
            if name == "--" {
                let rest = Some(args.collect());
                return Ok(Self { options, rest });
            }
            let name = name.into_string().map_err(|_| "a word is not UTF-8")?;
            if !known.contains(&name.as_str()) {
                return Err(format!("{name} is no word of this step"));
            }
            let value = args.next().ok_or_else(|| format!("{name} takes a value"))?;
            options.push((name, value));
        }
        Ok(Self {
            options,
            rest: None,
        })
    }

    fn all<'w>(&'w self, name: &'w str) -> impl Iterator<Item = &'w OsString> {
        let named = move |(option, _): &&(String, OsString)| option == name;
        self.options.iter().filter(named).map(|(_, value)| value)
    }

    /// The one value of `name`.
    fn one<'w>(&'w self, name: &'w str) -> Result<&'w OsString, String> {
        let mut values = self.all(name);
        match (values.next(), values.next()) {
            (Some(value), None) => Ok(value),
            (None, _) => Err(format!("{name} is required")),
            (Some(_), Some(_)) => Err(format!("{name} is given once")),
        }
    }

    /// The one value of `name`, read by `read`.
    fn parsed<T>(&self, name: &str, read: impl Fn(&str) -> Option<T>) -> Result<T, String> {
        let refused = || format!("{name} takes another value");
        read(self.one(name)?.to_str().ok_or_else(refused)?).ok_or_else(refused)
    }

    /// Every value of `name`, each read by `read`; at least one.
    fn each<T>(&self, name: &str, read: impl Fn(&str) -> Option<T>) -> Result<Vec<T>, String> {
        let refused = || format!("{name} takes another value");
        let read = |value: &OsString| value.to_str().and_then(&read).ok_or_else(refused);
        let values = self
            .all(name)
            .map(read)
            .collect::<Result<Vec<T>, String>>()?;
        if values.is_empty() {
            return Err(format!("{name} is required"));
        }
        Ok(values)
    }
}

fn number<T: std::str::FromStr>(text: &str) -> Option<T> {
    text.parse().ok()
}

/// A pool as `<kind>:<count>x<bytes>`.
fn pool(word: &str) -> Option<PoolSpec> {
    let (kind, size) = word.split_once(':')?;
    let (count, buffer_len) = size.split_once('x')?;
    let (_, kind) = KINDS.iter().find(|(name, _)| *name == kind)?;
    Some(PoolSpec {
        kind: *kind,
        count: number(count)?,
        buffer_len: number(buffer_len)?,
    })
}

/// A peer as `<IPv4>:<port>`.
fn peer(word: &str) -> Option<(Ipv4Addr, u16)> {
    let (address, port) = word.split_once(':')?;
    Some((number(address)?, number(port)?))
}

/// The step a command line names.
///
/// # Errors
///
/// The first word that is no step, missing, repeated, unknown to its step
/// or outside its grammar, as a sentence for the program's error stream.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Step, String> {
    let mut args = args.into_iter();
    let step = args.next().ok_or("the first word names the step")?;
    let state = |words: &Words| words.one("--state").map(PathBuf::from);
    match step.to_str() {
        Some(name @ ("serve" | "start-fail")) => {
            let words = Words::read(args, &START_WORDS)?;
            if words.rest.is_some() {
                return Err(format!("{name} takes no words behind --"));
            }
            let mappings = PathBuf::from(words.one("--mappings")?);
            if mappings.file_name() != Some(OsStr::new(MAPPINGS_NAME)) {
                return Err("--mappings names a state directory's `mappings` file".to_owned());
            }
            let millis = |text: &str| number(text).map(Duration::from_millis);
            let start = Start {
                state: state(&words)?,
                mappings,
                peers: words.each("--peer", peer)?,
                pools: words.each("--pool", pool)?,
                page: words.parsed("--page", |size| match size {
                    "2M" => Some(HugepageSize::TwoMiB),
                    "1G" => Some(HugepageSize::OneGiB),
                    _ => None,
                })?,
                nodes: words.parsed("--node", |node| NodeMask::from_nodes(&[number(node)?]))?,
                reserve: words.parsed("--reserve", number)?,
                descriptors: words.parsed("--descriptors", number)?,
                batch: words.parsed("--batch", number)?,
                port: words.parsed("--port", number)?,
                hugepage_dir: PathBuf::from(words.one("--hugepage-dir")?),
                recovery: words.parsed("--recovery-ms", millis)?,
                teardown: words.parsed("--teardown-ms", millis)?,
                dma: words
                    .parsed("--no-iommu", |posture| match posture {
                        "allowed" => Some(true),
                        "refused" => Some(false),
                        _ => None,
                    })
                    .map(|allow_no_iommu| DmaPolicy { allow_no_iommu })?,
            };
            Ok(if name == "serve" {
                Step::Serve(start)
            } else {
                Step::StartFail(start)
            })
        }
        Some("stop") => {
            let words = Words::read(args, &["--state"])?;
            let state = state(&words)?;
            match words.rest {
                Some(words) if !words.is_empty() => Ok(Step::Stop { state, words }),
                _ => Err("stop takes the service manager's stop behind --".to_owned()),
            }
        }
        Some("check") => {
            let words = Words::read(args, &["--state"])?;
            if words.rest.is_some() {
                return Err("check takes no words behind --".to_owned());
            }
            let state = state(&words)?;
            Ok(Step::Check { state })
        }
        _ => Err("the first word is serve, stop, start-fail or check".to_owned()),
    }
}

/// The free hugepages of each page size, by the size in kB.
pub(crate) type Free = BTreeMap<u64, u64>;

/// Reads the free hugepages of each page size under `root`, the kernel's
/// directory of hugepage pools; `None` where an entry or its count is
/// unreadable.
pub(crate) fn free_hugepages(root: &Path) -> Option<Free> {
    let mut free = Free::new();
    for entry in std::fs::read_dir(root).ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name();
        let size = name.to_str()?.strip_prefix("hugepages-")?;
        let size = number(size.strip_suffix("kB")?)?;
        let count = std::fs::read_to_string(entry.path().join("free_hugepages")).ok()?;
        free.insert(size, number(count.trim())?);
    }
    Some(free)
}

/// Whether `second` is lower than `first`: the same page sizes, none with
/// more free pages and one with fewer.
fn lower(second: &Free, first: &Free) -> bool {
    let no_higher = |(size, count): (&u64, &u64)| first.get(size).is_some_and(|was| count <= was);
    second.len() == first.len() && second.iter().all(no_higher) && second != first
}

/// A count as one record value: `<size>kB:<pages>` for each page size,
/// joined by commas, or `unread`.
fn counted(free: Option<&Free>) -> String {
    let Some(free) = free else {
        return "unread".to_owned();
    };
    let sizes = free.iter().map(|(size, count)| format!("{size}kB:{count}"));
    sizes.collect::<Vec<_>>().join(",")
}

/// The count a record value holds, as [`counted`] wrote it.
fn count_of(value: &str) -> Option<Free> {
    let size = |pair: &str| {
        let (size, count) = pair.split_once("kB:")?;
        Some((number(size)?, number(count)?))
    };
    let pairs = value.split(',').filter(|pair| !pair.is_empty());
    pairs.map(size).collect()
}

/// One state record: `key=value` pairs whose values hold no space, so the
/// record's line on standard output and its file hold the same pairs.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Record(Vec<(String, String)>);

impl Record {
    fn with(mut self, key: impl Into<String>, value: impl Display) -> Self {
        self.0.push((key.into(), value.to_string()));
        self
    }

    /// The record with each stage's time in microseconds, in the start's order.
    fn timed(mut self, times: &[(Stage, Duration)]) -> Self {
        for (stage, took) in times {
            self = self.with(format!("us.{stage:?}"), took.as_micros());
        }
        self
    }

    /// The record as one line: `tag`, then every pair.
    pub(crate) fn line(&self, tag: &str) -> String {
        let pairs = self.0.iter().map(|(key, value)| format!(" {key}={value}"));
        format!("{tag}{}", pairs.collect::<String>())
    }

    /// Publishes the record as `state`'s entry `name`, staged beside it and renamed into place.
    fn publish(&self, state: &Path, name: &str) -> std::io::Result<()> {
        let pairs = self.0.iter().map(|(key, value)| format!("{key}={value}\n"));
        let staged = state.join(format!("{name}.staged"));
        std::fs::write(&staged, pairs.collect::<String>())?;
        std::fs::rename(staged, state.join(name))
    }

    /// The pairs of `state`'s record `name`; `None` for an absent or
    /// unreadable record and for one of another format.
    fn read(state: &Path, name: &str) -> Option<BTreeMap<String, String>> {
        let text = std::fs::read_to_string(state.join(name)).ok()?;
        let pair = |line: &str| {
            line.split_once('=')
                .map(|(key, value)| (key.into(), value.into()))
        };
        let pairs: BTreeMap<String, String> = text.lines().map(pair).collect::<Option<_>>()?;
        (pairs.get("format").map(String::as_str) == Some(FORMAT)).then_some(pairs)
    }
}

/// How one start ended, as its end record holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct End {
    /// The step's word: `serve` or `start-fail`.
    word: String,
    /// Whether the start reached its body and reported ready.
    ready: bool,
    /// The acquisition stage that refused, `none` for a start that came up
    /// and `unstarted` for one that reached no stage.
    failed: String,
    /// The release stage that held, `none` for a release that ran to its end.
    held: String,
    first: Option<Free>,
    second: Option<Free>,
    third: Option<Free>,
}

impl End {
    /// Whether the release ran to its end, the third count equals the first and the second is lower.
    fn freed(&self) -> bool {
        let (Some(first), Some(second), Some(third)) = (&self.first, &self.second, &self.third)
        else {
            return false;
        };
        self.held == "none" && third == first && lower(second, first)
    }

    /// STATUS for the start's own word.
    pub(crate) fn ok(&self) -> bool {
        let reached = match self.word.as_str() {
            "serve" => self.ready,
            _ => self.failed == format!("{:?}", Stage::Stations),
        };
        reached && self.freed()
    }

    fn record(&self, times: &[(Stage, Duration)]) -> Record {
        Record::default()
            .with("format", FORMAT)
            .with("word", &self.word)
            .with("ready", self.ready)
            .with("failed", &self.failed)
            .with("held", &self.held)
            .with("first", counted(self.first.as_ref()))
            .with("second", counted(self.second.as_ref()))
            .with("third", counted(self.third.as_ref()))
            .with("ok", self.ok())
            .timed(times)
    }

    /// The end record of `state`, where it is whole.
    fn read(state: &Path) -> Option<Self> {
        let pairs = Record::read(state, END)?;
        let text = |key: &str| pairs.get(key).cloned();
        Some(Self {
            word: text("word")?,
            ready: text("ready")?.parse().ok()?,
            failed: text("failed")?,
            held: text("held")?,
            first: count_of(&text("first")?),
            second: count_of(&text("second")?),
            third: count_of(&text("third")?),
        })
    }
}

/// The program's own stage beside the port. It leases no device: it reads
/// its clock behind each acquisition stage, and the second count where it
/// is first asked for.
struct Probe<'c> {
    clock: Instant,
    times: Vec<(Stage, Duration)>,
    counts: &'c mut dyn FnMut() -> Option<Free>,
    /// The second count once read; an unreadable count reads `Some(None)`.
    second: Option<Option<Free>>,
}

impl Probe<'_> {
    /// COUNTS: the second count, read at the first call.
    fn held(&mut self) -> Option<&Free> {
        if self.second.is_none() {
            self.second = Some((self.counts)());
        }
        self.second.as_ref().and_then(Option::as_ref)
    }
}

impl<P: Platform> CallerStage<P> for Probe<'_> {
    type Error = Infallible;

    fn attach(&mut self, _: &mut ArenaRegistration<'_>) -> Result<(), Infallible> {
        Ok(())
    }

    fn check(&mut self, _: &ArenaRegistration<'_>, _: &BufferArena<P>) -> Result<(), Infallible> {
        Ok(())
    }

    /// Where the release begins, everything the start acquired is still held.
    fn stop(&mut self) -> Result<Option<DeviceStopped>, Infallible> {
        self.held();
        Ok(None)
    }

    fn detach(&mut self, _: &Unregistered<'_>) -> Result<(), Infallible> {
        Ok(())
    }

    fn reached(&mut self, stage: Stage) {
        let now = Instant::now();
        self.times.push((stage, now - self.clock));
        self.clock = now;
    }
}

fn complain(line: impl Display) {
    let _ = writeln!(std::io::stderr().lock(), "kestrike-client: {line}");
}

/// A step that ended otherwise than STATUS asks: its reason on the error stream, and status 1.
fn failed(reason: impl Display) -> u8 {
    complain(reason);
    1
}

/// One start over `stages`: COUNTS around the start and its release, then
/// the end record. `at_ready` gets the ready record of a `serve` that came
/// up, once it is published, and returns when the stop was asked for; its
/// `false` says that ready went unreported. Returns the end record and
/// whether it is published and reads `ok`.
#[expect(
    clippy::too_many_arguments,
    reason = "the bring-up's arguments, the count reader and the ready step"
)]
pub(crate) fn started<P: Platform, S: Stages<P>>(
    serve: bool,
    words: &Start,
    mappings: &Mappings,
    stages: &mut S,
    platform: P,
    supervisor: Arc<dyn Supervisor>,
    counts: &mut dyn FnMut() -> Option<Free>,
    at_ready: impl FnOnce(&Record) -> bool,
) -> (Record, bool) {
    let word = if serve { "serve" } else { "start-fail" };
    let first = counts();
    let began = Instant::now();
    let mut probe = Probe {
        clock: began,
        times: Vec::new(),
        counts,
        second: None,
    };
    let (config, mut budget) = (words.config(), EngineBudget::new(usize::MAX));
    let Ended { body, release } = start(
        stages,
        &config,
        mappings,
        supervisor,
        platform,
        &mut budget,
        &mut probe,
        |dataplane, probe| {
            let took = began.elapsed();
            let transport = Returned::Transport(dataplane.transport);
            if !serve {
                return (transport, false);
            }
            let record = Record::default()
                .with("format", FORMAT)
                .with("word", word)
                .with("first", counted(first.as_ref()))
                .with("second", counted(probe.held()))
                .with("start_us", took.as_micros())
                .timed(&probe.times);
            let published = record.publish(&words.state, READY);
            if let Err(error) = &published {
                complain(format_args!("the ready record: {error}"));
            }
            let ready = published.is_ok() && at_ready(&record);
            (transport, ready)
        },
    );
    let third = (probe.counts)();
    let unstarted = |error: &StartError<Infallible>| match error.stage() {
        Some(stage) => format!("{stage:?}"),
        None => "unstarted".to_owned(),
    };
    if let Err(error) = &body {
        complain(format_args!("the start failed: {error:?}"));
    }
    if let Err(held) = &release {
        complain(format_args!("the release held: {held:?}"));
    }
    let end = End {
        word: word.to_owned(),
        ready: body.as_ref().is_ok_and(|ready| *ready),
        failed: body.as_ref().err().map_or("none".to_owned(), unstarted),
        held: release.map_or_else(|held| format!("{:?}", held.stage), |_| "none".to_owned()),
        first,
        second: probe.second.flatten(),
        third,
    };
    let record = end.record(&probe.times);
    let published = record.publish(&words.state, END);
    if let Err(error) = &published {
        complain(format_args!("the end record: {error}"));
    }
    (record, published.is_ok() && end.ok())
}

/// How long a served start waits between two reads of the stop request.
const TURN: Duration = Duration::from_millis(50);

/// Tells the service manager's notify socket `socket` that the unit is ready.
fn notified(socket: &OsStr) -> std::io::Result<()> {
    let datagram = UnixDatagram::unbound()?;
    match socket.as_bytes().split_first() {
        // A leading `@` names a socket of the abstract namespace.
        Some((b'@', name)) => {
            let address = SocketAddr::from_abstract_name(name)?;
            datagram.send_to_addr(b"READY=1", &address)?;
        }
        _ => {
            datagram.send_to(b"READY=1", Path::new(socket))?;
        }
    }
    Ok(())
}

/// A start under SIGNAL: the guard, the start, and for a `serve` that came
/// up the ready line, the service manager's notify and the wait for its
/// stop. Prints the end record's line and returns the step's status.
#[expect(
    clippy::too_many_arguments,
    reason = "the start's arguments, the notify socket and the output"
)]
pub(crate) fn guarded<P: Platform, S: Stages<P>>(
    serve: bool,
    words: &Start,
    mappings: &Mappings,
    stages: &mut S,
    platform: P,
    supervisor: Arc<dyn Supervisor>,
    counts: &mut dyn FnMut() -> Option<Free>,
    notify: Option<&OsStr>,
    out: &mut dyn Write,
) -> u8 {
    let serving = match Serving::try_installed() {
        Ok(serving) => serving,
        Err(error) => return failed(format_args!("SIGTERM: {error}")),
    };
    let at_ready = |ready: &Record| {
        let told = writeln!(out, "{}", ready.line("READY"))
            .and_then(|()| out.flush())
            .and_then(|()| notify.map_or(Ok(()), notified));
        if let Err(error) = told {
            complain(format_args!("ready went unreported: {error}"));
            return false;
        }
        while !Serving::requested() {
            std::thread::park_timeout(TURN);
        }
        true
    };
    let (end, ok) = started(
        serve, words, mappings, stages, platform, supervisor, counts, at_ready,
    );
    drop(serving);
    let printed = writeln!(out, "{}", end.line("END")).is_ok();
    u8::from(!(ok && printed))
}

/// `serve` or `start-fail` over the process's native stages: RECORDS, the
/// mappings under their directory's lock, then the guarded start with a
/// parking supervisor.
fn native(
    serve: bool,
    words: &Start,
    notify: Option<&OsStr>,
    counts: &mut dyn FnMut() -> Option<Free>,
    out: &mut dyn Write,
) -> u8 {
    for name in [READY, END] {
        match std::fs::remove_file(words.state.join(name)) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return failed(format_args!("the {name} record: {error}")),
        }
    }
    let directory = match words.mappings.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let lock = match OwnerLock::acquire(directory) {
        Ok(lock) => lock,
        Err(error) => return failed(format_args!("the mappings' directory: {error}")),
    };
    let mappings = match lock.mappings() {
        Ok(mappings) => mappings,
        Err(error) => return failed(format_args!("the mappings: {error:?}")),
    };
    let supervisor = Arc::new(Park);
    guarded(
        serve,
        words,
        &mappings,
        &mut Native,
        LinuxPlatform,
        supervisor,
        counts,
        notify,
        out,
    )
}

/// `stop`: runs `words` as the service manager's stop of the unit, then
/// reads the end record by STATUS.
fn stop(state: &Path, words: &[OsString]) -> u8 {
    let Some((program, arguments)) = words.split_first() else {
        return failed("stop takes the service manager's stop behind --");
    };
    match Command::new(program).args(arguments).status() {
        Ok(status) if status.success() => {}
        Ok(status) => return failed(format_args!("the stop's words ended at {status}")),
        Err(error) => return failed(format_args!("the stop's words did not run: {error}")),
    }
    match End::read(state) {
        Some(end) if end.word == "serve" && end.ok() => 0,
        Some(end) => failed(format_args!(
            "the end record reads no stop that freed: {end:?}"
        )),
        None => failed("the state directory holds no whole end record"),
    }
}

/// `check`: one `RESULT` line from the host's count `host` and `state`'s
/// end record. `ok` is true only where both were read, the host's count
/// equals the recorded first count and the record reads a release that ran
/// to its end; `reason_code` names the first of these that fails.
pub(crate) fn check(state: &Path, host: Option<&Free>, out: &mut dyn Write) -> u8 {
    let end = End::read(state);
    let reason = match (host, &end) {
        (None, _) => Some("check:count"),
        (_, None) => Some("check:record"),
        (Some(host), Some(end)) => match &end.first {
            None => Some("check:first"),
            Some(first) if first != host => Some("check:unequal"),
            Some(_) if end.held != "none" => Some("check:release"),
            Some(_) => None,
        },
    };
    let ok = reason.is_none();
    let reason = reason.map_or("null".to_owned(), |code| format!("\"{code}\""));
    let line = format!(
        "RESULT {{\"ok\": {ok}, \"open\": null, \"reason_code\": {reason}, \"format_version\": null, \"first_hit_ms\": null, \"refill_s\": null}}"
    );
    match writeln!(out, "{line}") {
        Ok(()) => 0,
        Err(error) => failed(format_args!("standard output: {error}")),
    }
}

/// Runs the step `args` name, with `notify` as the service manager's notify
/// socket, and returns the program's status: 0 by STATUS, 1 for a step that
/// ended otherwise, 2 for words the program refuses.
pub fn run_client(args: impl IntoIterator<Item = OsString>, notify: Option<OsString>) -> u8 {
    let step = match parse(args) {
        Ok(step) => step,
        Err(error) => {
            complain(format_args!("{error}\n{USAGE}"));
            return 2;
        }
    };
    let mut counts = || free_hugepages(Path::new(HUGEPAGES));
    let out = &mut std::io::stdout().lock();
    match step {
        Step::Serve(words) => native(true, &words, notify.as_deref(), &mut counts, out),
        Step::StartFail(words) => native(false, &words, None, &mut counts, out),
        Step::Stop { state, words } => stop(&state, &words),
        Step::Check { state } => check(&state, counts().as_ref(), out),
    }
}
