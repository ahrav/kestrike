//! The `kestrike-reconciler` binary's commands and exit codes, run as child processes over the fixture files.
//!
//! The `run` cases re-execute this test binary as the child: under [`CHILD`], on the command line a parent
//! starts it with ([`child_of`]), its `runs::child` case calls
//! `run::serve`, the binary's own composition, over a fake store table and fake zone listings, then exits with the
//! run's exit code, so a signal and an exit code reach a real process. The fakes log every call, in order, into
//! `calls.json` before the child exits, and copy each tick's status files aside so the parent reads every tick's.
//! Under the `directory` scenario, whose refused ticks call no fake, the child's clock reads keep each published
//! document aside by the document's own `tick` ([`keep_by_tick`]).
//!
//! The `verdict` cases re-execute it the same way: under [`CHILD`] and [`LISTING`] its `verdicts::child` case calls
//! `process::verdict`, what the binary runs behind the construction of its volume listing, over the volume listing
//! [`LISTING`] names, and exits with its code. The injected listing is the one seam: the child reads the process's
//! own boot clock and writes to its own standard streams, and no case reaches a provider.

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

#[path = "../../kestrike/tests/support/version.rs"]
#[allow(
    dead_code,
    reason = "this target expects the lines of its own binary's formats alone"
)]
mod version;

#[path = "../../kestrike/tests/support/format_set_word.rs"]
#[allow(
    dead_code,
    reason = "this crate builds no kestrike-inspect, so the target runs no format-compare"
)]
mod format_set_word;

#[path = "../../kestrike/tests/support/format_set_refusal.rs"]
mod format_set_refusal;

#[path = "../../kestrike/tests/support/file_size_limit.rs"]
mod file_size_limit;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::num::{NonZeroU16, NonZeroU32};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fixture::Scratch;
use kestrike::failover::attachments::Unlisted;
use kestrike::failover::loss::Health;
use kestrike::failover::records::{Host, Namespace, Reach, Record, ShardRecord, VolumeId};
use kestrike::failover::report::Members;
use kestrike::failover::report::status::{
    CLASSES, SCHEMA, StatusKey, StatusReader, StoreAlarm, health_at,
};
use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::evidence::{
    Instance, ListedVolumeState, VolumeCondition, VolumeMemory, VolumeStatus,
};
use kestrike::failover::zone_loop::observe::volume_read;
use kestrike::failover::zone_loop::sources::{InstanceSource, ListedVolume, VolumeSource};
use kestrike::failover::zone_loop::status::Blocker;
use kestrike::net::ownership::{Shard, ShardGeneration};
use kestrike::storage::store::dynamo::{Exchange, Fault};
use kestrike::storage::store::{Item, Version, Watermark, Write};
use kestrike_aws::{CallFaults, Fault as CallFault, Stage, Step};
use kestrike_reconciler::sources::Refused;
use kestrike_reconciler::{config, part, process, run, signal};
use serde_json::{Value, json};

/// Names the scratch directory of the case that runs this binary as its child.
const CHILD: &str = "KESTRIKE_RECONCILER_CHILD";
/// The child's scenario: `steady`, `regression`, `directory`, `unpublished`, `withdrawn-unpublished`, `clock`,
/// `withdrawn-clock`, `absent`, `malformed`, `unopened`, `stopped`, `relisted`, `relisted-unpublished`,
/// `relisted-clock` or `late`.
const SCENARIO: &str = "KESTRIKE_RECONCILER_SCENARIO";
const AHEAD: &str = "KESTRIKE_RECONCILER_WALL_AHEAD_US";
/// The child adds [`AHEAD`] to its first `AHEAD_READS` wall-clock readings.
const AHEAD_READS: &str = "KESTRIKE_RECONCILER_WALL_AHEAD_READS";
/// The volume listing the `verdicts::child` case injects: `complete`, `failed`, `between` or `one-form`.
const LISTING: &str = "KESTRIKE_RECONCILER_LISTING";
/// The tick in whose volume listing the `steady` child waits for the parent's stop signal.
const PAUSED_TICK: usize = 3;
const FAULTED_TICK: usize = 2;
const NAMESPACE: Namespace = Namespace::new([7; 16]).unwrap();
/// The second line of a run names the fixture's table, the endpoint of the fixture's region and `NAMESPACE` as a
/// DynamoDB `TableId`.
const OPENED: &str = "kestrike-reconciler: store table \"kestrike-store\" at dynamodb.zz-fixture-1.amazonaws.com: \
                      opened, TableId 07070707-0707-0707-0707-070707070707";

fn opened(scratch: &Scratch) -> String {
    format!("{OPENED}, state {}", scratch.path().join("state").display())
}

/// The largest backward step of the wall clock during a run that the cases accept, in microseconds.
const WALL_STEP_US: u64 = 60_000_000;
/// The format 2 fixture contains a watermark with marks.
const MARKED: &[u8] =
    include_bytes!("../../kestrike/src/storage/store/fixtures/watermark-v2.marks");
/// The soft file size limit of the `limited` cases, in bytes.
const LIMIT: u64 = 64;

fn stage_marked(state: &Path) {
    stage(state, MARKED);
}

fn stage(state: &Path, bytes: &[u8]) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(state.join("watermark.tmp"))
        .unwrap();
    file.write_all(bytes).unwrap();
}

fn under_header(version: u16, digest: &str) -> Vec<u8> {
    let mut file = MARKED.to_vec();
    file[4..6].copy_from_slice(&version.to_be_bytes());
    for (byte, pair) in file[32..64].iter_mut().zip(digest.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap();
    }
    file
}

const KEPT_STEP: &str = "with the service stopped, move no kept staging entry and put no file in the place of \
                         `watermark` or under a staging name; see RB-control-plane step 3";
const WRITER_FIRST: &str = "with the service stopped, keep the `watermark` and each kept staging entry in place \
                            and run the binary that wrote the `watermark`, which reads it or names its damage; \
                            a staging entry that binary keeps as well goes by that binary's own line";
const KEPT_FAILED: &str = "with the service stopped, keep the `watermark` and each kept staging entry in place \
                           and restore nothing: the read of the `watermark` failed and told no format version: \
                           Too many levels of symbolic links (os error 40)";

/// `Some(bytes)` sets the process's soft file size limit to the lesser of `bytes` and the hard limit; `None` sets
/// it to the hard limit.
fn file_size_limit(bytes: Option<u64>) {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is a valid `rlimit`, which `getrlimit` fills before `setrlimit` reads it.
    unsafe {
        assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &raw mut limit), 0);
        limit.rlim_cur = bytes.map_or(limit.rlim_max, |bytes| bytes.min(limit.rlim_max));
        assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit), 0);
    }
}

fn limit_child(limited: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: between `fork` and `exec` the closure calls `signal`, `getrlimit` and `setrlimit`, which change
    // the child's SIGXFSZ disposition and soft file size limit.
    unsafe {
        limited.pre_exec(|| {
            let mut limit = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            if libc::signal(libc::SIGXFSZ, libc::SIG_DFL) == libc::SIG_ERR
                || libc::getrlimit(libc::RLIMIT_FSIZE, &raw mut limit) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            limit.rlim_cur = LIMIT.min(limit.rlim_max);
            match libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            }
        })
    };
}

/// The child retains the soft and hard `RLIMIT_CORE` values, in bytes, across `exec`.
fn core_limit_child(limited: &mut Command, soft: libc::rlim_t, hard: libc::rlim_t) {
    use std::os::unix::process::CommandExt;
    // SAFETY: between `fork` and `exec` the closure calls `setrlimit`, which changes the child's core limit alone.
    unsafe {
        limited.pre_exec(move || {
            let limit = libc::rlimit {
                rlim_cur: soft,
                rlim_max: hard,
            };
            match libc::setrlimit(libc::RLIMIT_CORE, &raw const limit) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            }
        })
    };
}

fn hard_core_limit() -> libc::rlim_t {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is a valid `rlimit`, which `getrlimit` fills.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_CORE, &raw mut limit) },
        0
    );
    limit.rlim_max
}

fn raises_a_zero_core_limit() -> bool {
    let mut probe = Command::new("/bin/true");
    core_limit_child(&mut probe, 0, 0);
    core_limit_child(&mut probe, 1, 1);
    match probe.status() {
        Ok(status) => status.success(),
        Err(refused) => {
            assert_eq!(refused.raw_os_error(), Some(libc::EPERM), "{refused}");
            false
        }
    }
}

/// Returns the soft and hard core limits from `/proc/<pid>/limits`.
fn core_limit(pid: u32) -> Option<(String, String)> {
    let limits = fs::read_to_string(format!("/proc/{pid}/limits")).ok()?;
    let mut values = limits
        .lines()
        .find_map(|line| line.strip_prefix("Max core file size"))?
        .split_whitespace();
    Some((values.next()?.to_owned(), values.next()?.to_owned()))
}

fn binary(args: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kestrike-reconciler"))
        .args(args)
        .output()
        .unwrap()
}

fn sha256sum(path: &Path) -> String {
    let output = Command::new("sha256sum").arg(path).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    text.split(' ').next().unwrap().to_owned()
}

fn command(name: &str, config: &Path) -> Output {
    binary(&[name.as_ref(), "--config".as_ref(), config.as_os_str()])
}

/// A `run` writes this line first when its hard core limit stays at zero.
const CORE_AT_ZERO: &str = "kestrike-reconciler: core limit: the hard limit of 0 bytes stays, since this process may \
                            not raise it: where the core pattern pipes to a collector, the kernel still hands \
                            it this process's memory\n";

/// When this process's hard core limit is zero, a child inherits that limit, and the text returned begins
/// after a leading [`CORE_AT_ZERO`].
fn stderr(output: &Output) -> String {
    let text = raw_stderr(output);
    match text.strip_prefix(CORE_AT_ZERO) {
        Some(rest) if hard_core_limit() == 0 => rest.to_owned(),
        _ => text,
    }
}

fn raw_stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Writes to `/dev/full` fail with `ENOSPC`.
fn full() -> fs::File {
    fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .unwrap()
}

/// `closed_pipe` returns the writer only after a probe write fails with `EPIPE`. A child that another case
/// forks while both ends are open holds a copy of the read end until its `execve`.
fn closed_pipe() -> fs::File {
    use std::io::Write;
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let mut writer = fs::File::from(std::os::fd::OwnedFd::from(writer));
    let until = Instant::now() + Duration::from_secs(10);
    let refusal = loop {
        match writer.write(b"x") {
            Err(refusal) => break refusal,
            Ok(_) => assert!(Instant::now() < until, "the pipe's read end stayed open"),
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(refusal.raw_os_error(), Some(libc::EPIPE));
    writer
}

/// Each row pairs a named stream with its expected write-error text.
fn refusing() -> [(&'static str, fs::File, String); 3] {
    let text = |errno| std::io::Error::from_raw_os_error(errno).to_string();
    let reader = fs::File::open("/dev/null").unwrap();
    [
        ("full", full(), text(libc::ENOSPC)),
        ("pipe", closed_pipe(), text(libc::EPIPE)),
        ("reader", reader, text(libc::EBADF)),
    ]
}

/// Sets the standard output of `command` to a stream that takes no byte more, a socket whose buffer the helper
/// filled, and returns the socket's other end. The fill ends where a write would block and fails the case at
/// any other error, so a stream that some other error ended is never taken for a full one. A program that
/// writes to its standard output waits in that write, so it stays alive until [`released`] reads the stream.
/// The caller drops `command` behind its spawn, since the command holds the stream's writing end.
fn at_a_full_stream(command: &mut Command) -> std::os::unix::net::UnixStream {
    use std::io::{ErrorKind, Write};
    use std::os::fd::OwnedFd;
    let (reader, mut writer) = std::os::unix::net::UnixStream::pair().unwrap();
    writer.set_nonblocking(true).unwrap();
    for piece in [&[b'.'; 4096][..], b"."] {
        loop {
            match writer.write(piece) {
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) => panic!("the fill of the stream: {error}"),
            }
        }
    }
    writer.set_nonblocking(false).unwrap();
    command.stdout(Stdio::from(OwnedFd::from(writer)));
    reader
}

/// Lets a `child` that waits at the stream of [`at_a_full_stream`] end: reads the stream's other end, `reader`,
/// to its end on a thread while the child's output is collected, and returns that output with the bytes the
/// stream held, the helper's filler first.
fn released(child: Child, mut reader: std::os::unix::net::UnixStream) -> (Output, Vec<u8>) {
    use std::io::Read;
    let mut held = Vec::new();
    let drained = std::thread::spawn(move || reader.read_to_end(&mut held).map(|_| held));
    let output = child.wait_with_output().unwrap();
    (output, drained.join().unwrap().unwrap())
}

/// Every call the child's fakes received, in order: `GetItem <key>` and `PutItem <key>` for the table, and the
/// describe action each listing call stands for.
type Log = Rc<RefCell<Vec<String>>>;

/// A store table holding `items`; a key in `once` is read once and then reads absent. A read of a key that starts
/// with a prefix in `faults` returns the fault of the first such prefix. A write is logged and returns a transport
/// fault. Where `limit` is set, the first answered read sets the process's soft file size limit to [`LIMIT`].
/// Where `rises` is set, each read of a record leaves it one version higher for the next.
/// Where `lost` is set, the first failed read of the tick it names stores a lost call in its cell; the table
/// numbers a tick by the census reads its log holds.
struct FakeTable {
    log: Log,
    items: BTreeMap<String, Item>,
    once: Vec<String>,
    link: Option<(PathBuf, PathBuf)>,
    limit: bool,
    rises: bool,
    faults: Vec<(&'static str, Fault)>,
    lost: Option<(usize, Rc<Cell<Option<CallFaults>>>)>,
}

impl Exchange for FakeTable {
    fn get(&mut self, key: &str) -> Result<Option<Item>, Fault> {
        self.log.borrow_mut().push(format!("GetItem {key}"));
        if let Some((_, fault)) = (self.faults.iter()).find(|(prefix, _)| key.starts_with(prefix)) {
            let census = (self.log.borrow().iter())
                .filter(|call| *call == "GetItem standbys#1")
                .count();
            if let Some((_, lost)) = self.lost.take_if(|(tick, _)| *tick == census) {
                let first = CallFault {
                    action: "GetItem",
                    stage: Stage::Connect,
                    step: Some(Step::Lookup),
                    kind: std::io::ErrorKind::TimedOut,
                    elapsed: Duration::from_secs(1),
                };
                lost.set(Some(CallFaults { first }));
            }
            return Err(fault.clone());
        }
        if let Some((file, name)) = self.link.take() {
            fs::hard_link(file, name).unwrap();
        }
        if std::mem::take(&mut self.limit) {
            file_size_limit(Some(LIMIT));
        }
        let item = self.items.get(key).cloned();
        if self.once.iter().any(|once| once == key) {
            self.items.remove(key);
        }
        if let (true, Some(held)) = (self.rises, self.items.get_mut(key)) {
            held.version = held.version.next().unwrap();
        }
        Ok(item)
    }

    fn write(&mut self, key: &str, _: &Write) -> Result<Version, Fault> {
        self.log.borrow_mut().push(format!("PutItem {key}"));
        Err(Fault::Transport)
    }

    fn namespace(&self) -> Namespace {
        NAMESPACE
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

/// The first failure each fake zone listing names where the scenario has it fail.
const UNLISTED: [&str; 2] = [
    "DescribeInstanceStatus answered HTTP 403 with the code UnauthorizedOperation",
    "DescribeVolumeStatus failed at Exchange after 10.000312s: timed out",
];

/// The zone's instance listing, which fails on every call where its flag is set.
struct FakeInstances(Log, bool);

impl InstanceSource for FakeInstances {
    fn instances(&mut self, _: Zone) -> Result<Vec<Instance>, Unlisted> {
        self.0
            .borrow_mut()
            .push("DescribeInstanceStatus".to_owned());
        if self.1 {
            Err(Unlisted)
        } else {
            Ok(Vec::new())
        }
    }
}

impl Refused for FakeInstances {
    fn refused(&self) -> Option<String> {
        self.1.then(|| UNLISTED[0].to_owned())
    }
}

/// The zone's volume listing. Each call after the first copies the status files the previous tick published, as
/// `status-<tick>.json` and `sealed-<tick>`. On tick `block` it then makes a directory at the staged name of
/// `status.json`, so that tick's publish fails. On tick `pause` it writes the `paused` marker, then waits up to 60 s
/// for the stop flag, so the parent's signal arrives during that tick, and the tick goes on once the flag is set.
/// Where `unlisted` is set, each call then fails.
struct FakeVolumes {
    log: Log,
    scratch: PathBuf,
    pause: Option<usize>,
    block: Option<usize>,
    relist: bool,
    unlisted: bool,
    uncaused: bool,
}

impl Refused for FakeVolumes {
    fn refused(&self) -> Option<String> {
        (self.unlisted && !self.uncaused).then(|| UNLISTED[1].to_owned())
    }
}

impl VolumeSource for FakeVolumes {
    fn volumes(&mut self, _: Zone) -> Result<Vec<ListedVolume>, Unlisted> {
        let tick = {
            let mut log = self.log.borrow_mut();
            log.push("DescribeVolumes".to_owned());
            log.iter().filter(|call| *call == "DescribeVolumes").count()
        };
        if tick > 1 {
            let state = self.scratch.join("state");
            let previous = tick - 1;
            let copy = |from: &str, to: String| fs::copy(state.join(from), self.scratch.join(to));
            copy("status.json", format!("status-{previous}.json")).unwrap();
            copy("status.sealed", format!("sealed-{previous}")).unwrap();
        }
        if self.block == Some(tick) {
            fs::create_dir(self.scratch.join("state").join(".status.json.staged")).unwrap();
        }
        if self.pause == Some(tick) {
            fs::write(self.scratch.join("paused"), b"").unwrap();
            let until = Instant::now() + Duration::from_secs(60);
            while !signal::stopping() {
                assert!(Instant::now() < until, "no stop signal arrived");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        if self.relist && tick == 1 {
            let mut directory: Value = serde_json::from_str(fixture::DIRECTORY).unwrap();
            directory["zone_hold"] = json!(true);
            fs::write(self.scratch.join("directory.json"), directory.to_string()).unwrap();
        }
        if self.unlisted {
            return Err(Unlisted);
        }
        Ok(Vec::new())
    }
}

/// The record of shard 1, owned by host 11 at `E = 1`, in the fake table's namespace.
fn shard_record() -> ShardRecord {
    ShardRecord {
        shard: Shard::new(1).unwrap(),
        generation: ShardGeneration::new(1).unwrap(),
        active: VolumeId::new("vol-0a").unwrap(),
        owner: Host::new(11).unwrap(),
        attempts: 1,
        spare: None,
        checkpoint: None,
        cut: 0,
        pages: NonZeroU16::new(1).unwrap(),
        page_cap: NonZeroU32::new(4096).unwrap(),
        namespace: NAMESPACE,
        ancestry: Default::default(),
        standby: None,
        reach: Reach::Shared,
        label: None,
        binding: None,
    }
}

fn configure(scratch: &Scratch) -> PathBuf {
    scratch.config(|config| {
        config["tick_us"] = json!(50_000);
        config["report_period_us"] = json!(3_000_001);
    })
}

/// `ServiceChild` calls `kill` and `wait` even during unwinding after a failed assertion.
struct ServiceChild(Child);

impl Drop for ServiceChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl ServiceChild {
    fn signal(&mut self, signal: libc::c_int) {
        assert!(self.running(), "the child exited before the signal");
        let pid = i32::try_from(self.0.id()).unwrap();
        // SAFETY: `running` found the child unreaped. As its sole reaper, `ServiceChild` keeps `pid` from being
        // reused before `kill`.
        assert_eq!(unsafe { libc::kill(pid, signal) }, 0);
    }

    fn running(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }
}

fn spawn(scratch: &Scratch, scenario: &str) -> ServiceChild {
    let config = configure(scratch);
    let init = command("init", &config);
    assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
    start(scratch, scenario)
}

fn start(scratch: &Scratch, scenario: &str) -> ServiceChild {
    let stderr = fs::File::create(scratch.path().join("stderr")).unwrap();
    start_with(scratch, scenario, Stdio::from(stderr))
}

/// Starts a further run over the same state directory, behind the removal of the earlier runs' copies of their
/// documents.
fn start_again(scratch: &Scratch, scenario: &str) -> ServiceChild {
    for entry in fs::read_dir(scratch.path()).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if name.starts_with("tick-") {
            fs::remove_file(&path).unwrap();
        }
    }
    start(scratch, scenario)
}

/// Starts the child of `scenario` with `stderr` as its standard error.
fn start_with(scratch: &Scratch, scenario: &str, stderr: Stdio) -> ServiceChild {
    ServiceChild(child_command(scratch, scenario, stderr).spawn().unwrap())
}

/// Each child started here has an invocation ID of its own, by which its document names the run that wrote it.
fn child_command(scratch: &Scratch, scenario: &str, stderr: Stdio) -> Command {
    static STARTED: AtomicU64 = AtomicU64::new(1);
    let invocation = format!("{:032x}", STARTED.fetch_add(1, Ordering::Relaxed));
    let stdout = fs::File::create(scratch.path().join("stdout")).unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "runs::child",
            "--exact",
            "--nocapture",
            "--test-threads",
            "1",
        ])
        .env(CHILD, scratch.path())
        .env(SCENARIO, scenario)
        .env("INVOCATION_ID", invocation)
        .stdout(Stdio::from(stdout))
        .stderr(stderr);
    command
}

fn replace_directory(scratch: &Path, version: u64) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut directory: Value = serde_json::from_str(fixture::DIRECTORY).unwrap();
    directory["version"] = json!(version);
    let staged = scratch.join(".directory.json.replaced");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staged)
        .unwrap();
    file.write_all(directory.to_string().as_bytes()).unwrap();
    fs::rename(&staged, scratch.join("directory.json")).unwrap();
}

/// The scratch directory that [`CHILD`] names, where the command line is the one a parent starts the child case
/// `name` with, or `None` where it is not: `name`, `--exact`, `--nocapture`, `--test-threads` and `1`, and no
/// further word. Any other command line starts no child, also where it selects the same one case: the two
/// first words in the other order or behind another option, or a further word behind the five, which can
/// select another case beside the child.
fn child_of(name: &str) -> Option<PathBuf> {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let scratch = std::env::var_os(CHILD).map(PathBuf::from)?;
    let started = words == [name, "--exact", "--nocapture", "--test-threads", "1"];
    started.then_some(scratch)
}

/// A child case runs its scenario only where the command line is a parent's ([`child_of`]). Under [`CHILD`],
/// with one of the two first words or both elsewhere, or with a further word behind the parent's five, libtest
/// still selects the one case, and each child returns at once: the case passes and the process
/// exits 0. A child that went on would end on a variable or a file that no parent gave it, with libtest's
/// status. The first four command lines move the two words together, in the other order and behind another
/// option, and each alone, `--exact` from its place behind the name and the name from its place ahead of
/// `--exact`; the fifth is a parent's line with the case's name once more behind it.
#[test]
fn a_child_whose_name_stands_elsewhere_on_the_command_line_runs_nothing() {
    let scratch = Scratch::new("child-guard");
    for name in [
        "runs::child",
        "verdicts::child",
        "long_ticks::child",
        "unread_shards::child",
        "listed_disks::child",
        "undecoded_lookups::child",
        "running_file::child",
    ] {
        let lines: [&[&str]; 5] = [
            &["--exact", name, "--nocapture", "--test-threads", "1"],
            &["--nocapture", name, "--exact", "--test-threads", "1"],
            &[name, "--nocapture", "--exact", "--test-threads", "1"],
            &["--nocapture", "--exact", name, "--test-threads", "1"],
            &[name, "--exact", "--nocapture", "--test-threads", "1", name],
        ];
        for words in lines {
            let output = Command::new("/proc/self/exe")
                .args(words)
                .env(CHILD, scratch.path())
                .output()
                .unwrap();
            let printed = String::from_utf8_lossy(&output.stdout);
            let code = output.status.code();
            assert_eq!(code, Some(0), "{words:?}: {printed}{}", stderr(&output));
            let passed = format!("test {name} ... ok\n");
            assert!(printed.contains(&passed), "{words:?}: {printed}");
            assert!(printed.contains("test result: ok. 1 passed;"), "{words:?}");
        }
    }
}

/// Waits up to 60 s for `child` to exit and returns its exit code.
fn exit_code(child: &mut ServiceChild) -> Option<i32> {
    let until = Instant::now() + Duration::from_secs(60);
    while Instant::now() < until {
        if let Some(status) = child.0.try_wait().unwrap() {
            return status.code();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("the child did not exit within 60 s");
}

/// The status lines the child printed, one per tick. Under `--nocapture` libtest writes `test runs::child ... `
/// ahead of the case's first output line, so a status line is read from its `tick=` field on.
fn status_lines(scratch: &Scratch) -> Vec<String> {
    let stdout = fs::read_to_string(scratch.path().join("stdout")).unwrap_or_default();
    stdout
        .lines()
        .filter_map(|line| line.find("tick=").map(|at| line[at..].to_owned()))
        .collect()
}

/// Waits up to 60 s for a status line after the first `after` lines that `holds` accepts, and returns its index.
fn await_line(scratch: &Scratch, after: usize, holds: impl Fn(&str) -> bool) -> usize {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        let lines = status_lines(scratch);
        if let Some(at) = (after..lines.len()).find(|&at| holds(&lines[at])) {
            return at;
        }
        assert!(Instant::now() < until, "no such status line in {lines:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn await_pause(scratch: &Scratch, child: &mut ServiceChild) {
    let paused = scratch.path().join("paused");
    let until = Instant::now() + Duration::from_secs(60);
    while !paused.exists() {
        assert!(Instant::now() < until, "the child never paused");
        assert!(child.running(), "the child exited early");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

/// Copies the document the state directory under `scratch` holds to `tick-<tick>.json`, named by the document's own
/// `tick`, unless that copy stands; the copy is staged and renamed, so a reader sees it whole. The service reads its
/// clock behind each publish and ahead of the next one, so a child that calls this at each clock read keeps every
/// tick's document, also of a tick that reads no source and so calls no fake. It leaves out each document that does
/// not name this child's run, as the one of an earlier run, which stands until this run's first publish. A child
/// with no invocation ID of 32 lowercase hexadecimal digits keeps the documents that name none.
fn keep_by_tick(scratch: &Path) {
    let Ok(bytes) = fs::read(scratch.join("state").join("status.json")) else {
        return;
    };
    let document: Value = serde_json::from_slice(&bytes).unwrap();
    let digits = |id: &str| id.bytes().all(|byte| b"0123456789abcdef".contains(&byte));
    let own = std::env::var("INVOCATION_ID").ok();
    let own = own.filter(|id| id.len() == 32 && digits(id));
    if document["run"]["invocation"].as_str() != own.as_deref() {
        return;
    }
    let tick = document["tick"].as_u64().unwrap();
    let kept = scratch.join(format!("tick-{tick}.json"));
    if !kept.exists() {
        let staged = scratch.join(format!(".tick-{tick}.staged"));
        fs::write(&staged, &bytes).unwrap();
        fs::rename(&staged, &kept).unwrap();
    }
}

/// The document of the tick that printed the status line at index `at`, read by that line's `tick` from the copy
/// [`keep_by_tick`] makes: waits up to 60 s for the copy. A read of `status.json` in its place could meet a later
/// tick's document.
fn document_at(scratch: &Scratch, at: usize) -> Value {
    let line = status_lines(scratch).swap_remove(at);
    let tick = line["tick=".len()..].split(' ').next().unwrap();
    let tick: u64 = tick.parse().unwrap();
    let kept = scratch.path().join(format!("tick-{tick}.json"));
    let until = Instant::now() + Duration::from_secs(60);
    while !kept.exists() {
        assert!(Instant::now() < until, "no copy of tick {tick}'s document");
        std::thread::sleep(Duration::from_millis(10));
    }
    let document = read_json(&kept);
    assert_eq!(document["tick"], json!(tick), "{document}");
    document
}

fn wall_us() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    u64::try_from(since.as_micros()).unwrap()
}

/// The child's logged calls.
fn calls(scratch: &Scratch) -> (Value, Vec<String>) {
    let record = read_json(&scratch.path().join("calls.json"));
    let calls = (record["calls"].as_array().unwrap().iter())
        .map(|call| call.as_str().unwrap().to_owned())
        .collect();
    (record["exit"].clone(), calls)
}

/// `init` and the refusals every command shares.
mod init {
    use super::*;

    #[test]
    fn init_exits_0_and_a_second_init_exits_4_with_the_watermark_unchanged() {
        let scratch = Scratch::new("init-twice");
        let config = scratch.config(|_| {});
        let first = command("init", &config);
        assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
        let printed = String::from_utf8(first.stdout).unwrap();
        let opens = format!(
            "kestrike-reconciler: recorded the empty watermark in {}\nkestrike-reconciler: zone=1 name=zz-fixture-1a writer=900; \
             times in force, in microseconds and in seconds: report_period_us=10000000 (10 s), \
             tick_us=10000000 (10 s), ",
            scratch.path().join("state").display()
        );
        assert!(printed.starts_with(&opens), "{printed}");
        assert!(printed.ends_with("clock_error=5\n"), "{printed}");
        assert_eq!(printed.lines().count(), 2, "{printed}");
        let watermark = scratch.path().join("state").join("watermark");
        let recorded = fs::read(&watermark).unwrap();
        let second = command("init", &config);
        assert_eq!(second.status.code(), Some(4), "{}", stderr(&second));
        assert!(second.stdout.is_empty(), "{second:?}");
        assert!(
            stderr(&second).contains("a watermark is already recorded"),
            "{}",
            stderr(&second)
        );
        assert_eq!(fs::read(&watermark).unwrap(), recorded);
    }

    #[test]
    fn init_exits_1_naming_standard_output_and_the_recorded_watermark_where_the_stream_refuses_its_report()
     {
        for (name, stream, error) in refusing() {
            let scratch = Scratch::new(&format!("init-refused-{name}"));
            let config = scratch.config(|_| {});
            let state = scratch.path().join("state");
            let refused = Command::new(env!("CARGO_BIN_EXE_kestrike-reconciler"))
                .args(["init".as_ref(), "--config".as_ref(), config.as_os_str()])
                .stdout(stream)
                .output()
                .unwrap();
            let line = format!(
                "kestrike-reconciler: standard output: {error}; recorded the empty watermark in {}\n",
                state.display()
            );
            assert_eq!(
                (refused.status.code(), stderr(&refused)),
                (Some(1), line),
                "{name}"
            );
            assert!(state.join("watermark").exists(), "{name}");
            assert_eq!(command("init", &config).status.code(), Some(4), "{name}");
        }
    }

    #[test]
    fn init_names_its_zone_and_its_writer_ahead_of_the_times_in_force() {
        for (zone, writer) in [(1, 900), (7, 4407), (4407, 7)] {
            let scratch = Scratch::new(&format!("init-names-{zone}-{writer}"));
            let config = scratch.config(|config| {
                config["zone"] = json!(zone);
                config["writer"] = json!(writer);
            });
            let listed = scratch.path().join("directory.json");
            let mut directory = read_json(&listed);
            directory["zone"] = json!(zone);
            for host in directory["hosts"].as_array_mut().unwrap() {
                host["zone"] = json!(zone);
            }
            fs::write(&listed, directory.to_string()).unwrap();
            let output = command("init", &config);
            assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
            let printed = String::from_utf8(output.stdout).unwrap();
            let opens = format!(
                "kestrike-reconciler: zone={zone} name=zz-fixture-1a writer={writer}; times in force, in "
            );
            let named = printed.lines().filter(|line| line.starts_with(&opens));
            assert_eq!(named.count(), 1, "{printed}");
            assert_eq!(printed.matches("writer=").count(), 1, "{printed}");
        }
    }

    #[test]
    fn init_names_the_configured_zone_name_beside_the_zone() {
        for name in ["zz-fixture-1a", "zz-fixture-1b"] {
            let scratch = Scratch::new(&format!("init-name-{name}"));
            let config = scratch.config(|config| config["name"] = json!(name));
            let output = command("init", &config);
            assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
            let printed = String::from_utf8(output.stdout).unwrap();
            let opens =
                format!("kestrike-reconciler: zone=1 name={name} writer=900; times in force, in ");
            let named = printed.lines().filter(|line| line.starts_with(&opens));
            assert_eq!(named.count(), 1, "{printed}");
        }
    }

    #[test]
    fn an_init_over_a_kept_staged_watermark_exits_4_naming_it_and_both_files_stay() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = Scratch::new("init-staged");
        let config = scratch.config(|_| {});
        let first = command("init", &config);
        assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
        let state = scratch.path().join("state");
        let recorded = fs::read(state.join("watermark")).unwrap();
        let staged = state.join("watermark.tmp");
        fs::write(&staged, b"a cut watermark").unwrap();
        fs::set_permissions(&staged, fs::Permissions::from_mode(0o600)).unwrap();
        let second = command("init", &config);
        assert_eq!(second.status.code(), Some(4), "{}", stderr(&second));
        let named = format!(
            "kept the staging entry \"watermark.tmp\" in {}: bytes its record's proof refuses; with the \
             service stopped, move no kept staging entry and put no file in the place of `watermark` or under a \
             staging name; see RB-control-plane step 3",
            state.display()
        );
        assert!(stderr(&second).contains(&named), "{}", stderr(&second));
        assert_eq!(fs::read(state.join("watermark")).unwrap(), recorded);
        assert_eq!(
            fs::read(state.join("watermark.tmp")).unwrap(),
            b"a cut watermark"
        );
    }

    #[test]
    fn an_init_over_an_empty_staged_watermark_names_its_removal_on_standard_error() {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
        let scratch = Scratch::new("init-swept");
        let config = scratch.config(|_| {});
        let state = scratch.path().join("state");
        fs::DirBuilder::new().mode(0o700).create(&state).unwrap();
        let staged = state.join("watermark.tmp");
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true).mode(0o600);
        drop(options.open(&staged).unwrap());
        let init = command("init", &config);
        assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
        let removed = format!(
            "kestrike-reconciler: removed the staging entry \"watermark.tmp\" in {}: a file of user {} with one \
             name, empty\n",
            state.display(),
            fs::metadata("/proc/self").unwrap().uid()
        );
        assert!(stderr(&init).starts_with(&removed), "{}", stderr(&init));
        assert!(!staged.exists(), "the sweep removed the empty stage");
        let recorded = fs::metadata(state.join("watermark")).map(|meta| meta.len() > 0);
        assert_eq!(recorded.ok(), Some(true), "the init recorded its watermark");
    }

    #[test]
    fn an_init_whose_standard_error_stalls_at_a_removal_line_holds_no_lock_of_the_state_directory()
    {
        use std::io::{Read, Write};
        use std::os::fd::OwnedFd;
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
        use std::os::unix::net::UnixStream;
        let scratch = Scratch::new("init-swept-stalled");
        let config = scratch.config(|_| {});
        let state = scratch.path().join("state");
        fs::DirBuilder::new().mode(0o700).create(&state).unwrap();
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true).mode(0o600);
        drop(options.open(state.join("watermark.tmp")).unwrap());
        let (mut reader, mut writer) = UnixStream::pair().unwrap();
        writer.set_nonblocking(true).unwrap();
        for piece in [&[b'.'; 4096][..], b"."] {
            while writer.write(piece).is_ok() {}
        }
        writer.set_nonblocking(false).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_kestrike-reconciler"))
            .args(["init".as_ref(), "--config".as_ref(), config.as_os_str()])
            .stdout(Stdio::piped())
            .stderr(Stdio::from(OwnedFd::from(writer)))
            .spawn()
            .unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        let recorded = || fs::metadata(state.join("watermark")).is_ok_and(|meta| meta.len() > 0);
        let directory = fs::File::open(&state).unwrap();
        let mut free = false;
        while !free && Instant::now() < until {
            free = recorded() && directory.try_lock().is_ok();
            if !free {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let recorded = recorded();
        let waits = child.try_wait().unwrap().is_none();
        drop(directory);
        let mut filler = Vec::new();
        let drained = std::thread::spawn(move || reader.read_to_end(&mut filler).map(|_| filler));
        let output = child.wait_with_output().unwrap();
        let said = drained.join().unwrap().unwrap();
        let said = String::from_utf8_lossy(&said);
        let removed = format!(
            "kestrike-reconciler: removed the staging entry \"watermark.tmp\" in {}: a file of user {} with one \
             name, empty\n",
            state.display(),
            fs::metadata("/proc/self").unwrap().uid()
        );
        assert_eq!(
            (recorded, free, waits, output.status.code()),
            (true, true, true, Some(0)),
            "(the watermark is recorded, the directory's lock is free, the init waits on its stream, its exit)"
        );
        assert_eq!(said.trim_start_matches('.'), removed);
    }

    #[test]
    fn an_open_over_a_stage_kept_for_its_own_bytes_takes_its_step_from_one_load_of_the_watermark_beside_it()
     {
        let (version, digest) = runs::UNREAD_HEADERS[1];
        let unread = under_header(version, digest);
        assert_eq!(
            version, 4,
            "the header of a version this build does not read"
        );
        let writer = format!(
            "the file `watermark` states format version 4, this build reads versions 2 and 3; {WRITER_FIRST}"
        );
        let rows = [
            ("a watermark this build reads", Some(MARKED), KEPT_STEP),
            ("a watermark of version 4", Some(&unread[..]), &writer[..]),
            ("a symbolic link at the watermark's name", None, KEPT_FAILED),
        ];
        for name in ["init", "run"] {
            for (case, beside, step) in rows {
                let scratch = Scratch::new("own-stage");
                let config = scratch.config(|_| {});
                let first = command("init", &config);
                assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
                let state = scratch.path().join("state");
                let (watermark, elsewhere) =
                    (state.join("watermark"), scratch.path().join("elsewhere"));
                match beside {
                    Some(file) => fs::write(&watermark, file).unwrap(),
                    None => {
                        fs::rename(&watermark, &elsewhere).unwrap();
                        std::os::unix::fs::symlink(&elsewhere, &watermark).unwrap();
                    }
                }
                let held = fs::read(&watermark).unwrap();
                let past = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
                let touched = fs::OpenOptions::new().write(true).open(&watermark).unwrap();
                touched.set_modified(past).unwrap();
                drop(touched);
                stage(&state, &unread);
                let opened = command(name, &config);
                let line = format!(
                    "kestrike-reconciler: state directory {0}: kept the staging entry \"watermark.tmp\" in {0}: \
                     bytes its record's proof refuses; {step}\n",
                    state.display()
                );
                let stand = (
                    fs::read(&watermark).unwrap() == held,
                    fs::metadata(&watermark).unwrap().modified().unwrap() == past,
                    fs::symlink_metadata(&watermark).unwrap().is_symlink() == beside.is_none(),
                    fs::read(state.join("watermark.tmp")).unwrap() == unread,
                );
                assert_eq!(
                    (opened.status.code(), stderr(&opened), stand),
                    (Some(4), line, (true, true, true, true)),
                    "(the exit, standard error, (the watermark holds its bytes, it keeps the modification \
                     time set ahead of the command, its entry is the one placed, the stage holds its \
                     bytes)): `{name}` beside {case}"
                );
            }
        }
    }

    #[test]
    fn an_init_whose_write_back_passes_the_file_size_limit_exits_4_naming_the_kept_stage() {
        let scratch = Scratch::new("init-limited");
        let config = scratch.config(|_| {});
        let first = command("init", &config);
        assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
        let state = scratch.path().join("state");
        let recorded = fs::read(state.join("watermark")).unwrap();
        stage_marked(&state);
        let mut limited = Command::new(env!("CARGO_BIN_EXE_kestrike-reconciler"));
        limited.args(["init".as_ref(), "--config".as_ref(), config.as_os_str()]);
        limit_child(&mut limited);
        let second = limited.output().unwrap();
        let said = stderr(&second);
        assert_eq!(second.status.code(), Some(4), "{:?}: {said}", second.status);
        let named = format!(
            "kept the staging entry \"watermark.tmp\" in {}: its read failed: it holds marks and the \
             write-back of the log \"watermark\" beside it failed: File too large (os error 27)",
            state.display()
        );
        assert!(said.contains(&named), "{said}");
        assert_eq!(fs::read(state.join("watermark")).unwrap(), recorded);
        assert_eq!(fs::read(state.join("watermark.tmp")).unwrap(), MARKED);
    }

    /// Each command refuses the configuration ahead of any state: behind each one the `state` path names no
    /// entry, a link that leads nowhere included, and each of the three fixture files holds the bytes it had.
    /// A refused command prints nothing on standard output. Its standard error, as `stderr` gives it, holds
    /// the one line that names the configuration's path and its first failed check, and nothing more:
    /// `stderr` takes out the line [`CORE_AT_ZERO`], which a `run` writes ahead of its load where it inherits
    /// a hard core limit of zero that it may not raise. NO-FILE-VALUE at the process: the
    /// line of a marked string in `pages` and of a file that is the bare marked string is the fault's kind
    /// and its place, the closing quote of the mark on the file's one line, the line of a planted `format`
    /// is the fixed sentence `configuration file: a format other than 2`, which holds no check's name, and
    /// the line of a window too short and of a window that reaches its settle time is the name of the check
    /// with its requirement. No line holds the mark or the planted number.
    #[test]
    fn a_refused_configuration_exits_2_naming_its_first_failed_check() {
        const MARK: &str = "zq7-marked-by-the-case";
        const NUMBER: u32 = 3_062_911_577;
        let scratch = Scratch::new("refused-config");
        let written = |edit: &dyn Fn(&mut Value)| {
            fs::read_to_string(scratch.config(|config| edit(config))).unwrap()
        };
        let marked = written(&|config| config["pages"] = json!(MARK));
        let wrong = "configuration file: a value of the wrong type at line 1 column";
        let number = NUMBER.to_string();
        let rows: [(&str, String, Option<&str>, String); 6] = [
            (
                "a zero tick",
                written(&|config| config["tick_us"] = json!(0)),
                None,
                "zone configuration refused: Zero(TickUs): `tick_us` must be above 0".to_owned(),
            ),
            (
                "a marked string in `pages`",
                marked.clone(),
                Some(MARK),
                format!(
                    "{wrong} {}",
                    marked.find(MARK).unwrap() + MARK.len() + 1
                ),
            ),
            (
                "a bare marked string",
                format!("\"{MARK}\""),
                Some(MARK),
                format!("{wrong} {}", MARK.len() + 2),
            ),
            (
                "a planted format",
                written(&|config| config["format"] = json!(NUMBER)),
                Some(&number),
                "configuration file: a format other than 2".to_owned(),
            ),
            (
                "a window too short",
                written(&|config| {
                    config["owner"]["window"] = json!(NUMBER);
                    config["owner"]["report_deadline"] = json!(NUMBER);
                }),
                Some(&number),
                "zone configuration refused: Bounds(WindowTooShort): `owner.window` must be above the larger \
                 of `owner.report_period` and `owner.report_deadline`, plus `owner.report_deadline` plus \
                 `owner.clock_error`"
                    .to_owned(),
            ),
            (
                "a window that reaches its settle time",
                written(&|config| {
                    config["owner"]["window"] = json!(NUMBER);
                    config["detach_settle_us"] = json!(NUMBER);
                }),
                Some(&number),
                "zone configuration refused: WindowSettle: `owner.window` times 1226000 must be below \
                 `detach_settle_us` times 774000: raise `detach_settle_us`, or lower each owner's window and \
                 `owner.window` with it"
                    .to_owned(),
            ),
        ];
        let inputs = || {
            ["config.json", "directory.json", "status.key"]
                .map(|name| fs::read(scratch.path().join(name)).unwrap())
        };
        for (place, file, planted, refusal) in rows {
            let config = scratch.write("config.json", &file);
            let original = inputs();
            let line = format!("kestrike-reconciler: {}: {refusal}\n", config.display());
            for name in ["init", "run", "verdict"] {
                let output = command(name, &config);
                assert_eq!(output.status.code(), Some(2), "{place}, {name}");
                assert!(output.stdout.is_empty(), "{place}, {name}: {output:?}");
                let printed = stderr(&output);
                assert!(
                    planted.is_none_or(|planted| !printed.contains(planted)),
                    "{place}, {name}: standard error holds the planted value"
                );
                assert_eq!(printed, line, "{place}, {name}");
                let absent = fs::symlink_metadata(scratch.path().join("state")).unwrap_err();
                assert_eq!(
                    absent.kind(),
                    std::io::ErrorKind::NotFound,
                    "{place}, {name}"
                );
                assert!(
                    inputs() == original,
                    "{place}, {name}: a fixture file changed"
                );
            }
        }
    }

    #[test]
    fn a_file_of_format_1_ends_each_command_at_exit_2_on_a_line_that_names_replacement() {
        let scratch = Scratch::new("former-format");
        let layout = json!({ "units": 64, "slots": 3, "slot_units": 3, "entries": 64 });
        for replacement in [Some(layout), None] {
            let config = scratch.config(|config| {
                config["format"] = json!(1);
                if let Some(layout) = &replacement {
                    config["replacement"] = layout.clone();
                }
            });
            let line = format!(
                "kestrike-reconciler: {}: configuration file: format 1, expected 2, which states no \
                 `replacement`\n",
                config.display()
            );
            let candidate = scratch.path().join("directory.json");
            for name in ["init", "run", "verdict", "check"] {
                let mut args = vec![name.as_ref(), "--config".as_ref(), config.as_os_str()];
                if name == "check" {
                    args.extend(["--candidate".as_ref(), candidate.as_os_str()]);
                }
                let output = binary(&args);
                assert_eq!(output.status.code(), Some(2), "{name}");
                assert!(output.stdout.is_empty(), "{name}: {output:?}");
                assert_eq!(stderr(&output), line, "{name}");
                let absent = fs::symlink_metadata(scratch.path().join("state")).unwrap_err();
                assert_eq!(absent.kind(), std::io::ErrorKind::NotFound, "{name}");
            }
        }
    }

    #[test]
    fn a_refusal_with_standard_error_at_the_file_size_limit_exits_2_and_by_no_signal() {
        use std::os::unix::process::ExitStatusExt;
        let scratch = Scratch::new("refusal-limit");
        let config = scratch.config(|config| config["format"] = json!(1));
        let candidate = scratch.path().join("directory.json");
        let full = "x".repeat(LIMIT as usize);
        let loaded = |name: &'static str| -> (&str, Vec<&std::ffi::OsStr>) {
            (
                name,
                vec![name.as_ref(), "--config".as_ref(), config.as_os_str()],
            )
        };
        let mut checked = loaded("check");
        checked
            .1
            .extend(["--candidate".as_ref(), candidate.as_os_str()]);
        let unworded = ("check with no candidate", loaded("check").1);
        let rows = [
            loaded("init"),
            loaded("run"),
            loaded("verdict"),
            checked,
            unworded,
        ];
        for (row, (name, args)) in rows.into_iter().enumerate() {
            let plain = binary(&args);
            assert_eq!(plain.status.code(), Some(2), "{name}");
            assert!(
                !plain.stderr.is_empty(),
                "{name}: the run owes standard error a line"
            );
            let log = scratch.write(&format!("refusal-{row}"), &full);
            let at_limit = fs::OpenOptions::new().append(true).open(&log).unwrap();
            let mut limited = Command::new(env!("CARGO_BIN_EXE_kestrike-reconciler"));
            limited.args(&args);
            limit_child(&mut limited);
            let limited = limited.stderr(at_limit).output().unwrap();
            assert_eq!(
                (limited.status.signal(), limited.status.code()),
                (None, Some(2)),
                "{name}"
            );
            assert!(limited.stdout.is_empty(), "{name}: {limited:?}");
            assert_eq!(fs::read_to_string(&log).unwrap(), full, "{name}");
        }
    }

    /// `/proc/self/root` names the process's root, so the path reaches the configuration file through links of
    /// procfs. `init` and `run` load by the walk, which refuses such a link by name, ahead of the state
    /// directory's creation. `verdict` loads as the kernel resolves the path, so it reads the file and refuses
    /// the zero tick the file holds, ahead of any listing.
    #[test]
    fn init_and_run_refuse_a_configuration_path_through_a_link_of_procfs_that_verdict_loads() {
        let scratch = Scratch::new("procfs");
        let config = scratch.config(|config| config["tick_us"] = json!(0));
        let through = Path::new("/proc/self/root").join(config.strip_prefix("/").unwrap());
        assert_eq!(fs::read(&through).unwrap(), fs::read(&config).unwrap());
        let line = format!(
            "kestrike-reconciler: {}: configuration file: the path passes a symbolic link of procfs, which can \
             name an object and no path\n",
            through.display()
        );
        for name in ["init", "run"] {
            let output = command(name, &through);
            assert_eq!(output.status.code(), Some(2), "{name}");
            assert!(output.stdout.is_empty(), "{name}: {output:?}");
            assert_eq!(stderr(&output), line, "{name}");
            let absent = fs::symlink_metadata(scratch.path().join("state")).unwrap_err();
            assert_eq!(absent.kind(), std::io::ErrorKind::NotFound, "{name}");
        }
        let output = command("verdict", &through);
        assert_eq!(output.status.code(), Some(2));
        let line = format!(
            "kestrike-reconciler: {}: zone configuration refused: Zero(TickUs): `tick_us` must be above 0\n",
            through.display()
        );
        assert_eq!(stderr(&output), line);
    }

    #[test]
    fn init_and_run_refuse_an_input_file_inside_the_state_directory_with_exit_2() {
        let scratch = Scratch::new("aliased");
        let state = scratch.path().join("state");
        let config = scratch.config(|_| {});
        assert_eq!(command("init", &config).status.code(), Some(0));
        let inside = state.join("status.json");
        scratch.config(|config| config["directory"] = json!(inside));
        fs::rename(scratch.path().join("directory.json"), &inside).unwrap();
        let before = fs::read(&inside).unwrap();
        let line = format!(
            "kestrike-reconciler: configuration field \"directory\": its file stands in the state directory {} \
             or is reached through it, which the service writes\n",
            state.display()
        );
        for name in ["init", "run"] {
            let output = command(name, &config);
            assert_eq!(output.status.code(), Some(2), "{name}");
            assert!(output.stdout.is_empty(), "{name}: {output:?}");
            assert_eq!(stderr(&output), line, "{name}");
            assert_eq!(fs::read(&inside).unwrap(), before, "{name}");
        }
    }

    #[test]
    fn init_refuses_an_input_that_a_link_at_status_json_names_and_leaves_the_link() {
        let inputs = [
            ("directory", "directory.json"),
            ("status_key", "status.key"),
        ];
        for (field, input) in inputs {
            for relative in [false, true] {
                let scratch = Scratch::new("aliased-link-init");
                let state = scratch.path().join("state");
                let config = scratch.config(|_| {});
                fs::create_dir(&state).unwrap();
                let mode = std::os::unix::fs::PermissionsExt::from_mode(0o700);
                fs::set_permissions(&state, mode).unwrap();
                let target = match relative {
                    true => Path::new("..").join(input),
                    false => scratch.path().join(input),
                };
                let link = state.join("status.json");
                std::os::unix::fs::symlink(&target, &link).unwrap();
                let output = command("init", &config);
                let line = format!(
                    "kestrike-reconciler: configuration field {field:?}: its file stands in the state directory \
                     {} or is reached through it, which the service writes\n",
                    state.display()
                );
                assert_eq!(
                    (output.status.code(), stderr(&output)),
                    (Some(2), line),
                    "{input}, relative {relative}"
                );
                assert_eq!(fs::read_link(&link).unwrap(), target, "{input}");
                let entries = fs::read_dir(&state).unwrap().count();
                assert_eq!(entries, 1, "{input}: the link is the directory's one entry");
            }
        }
    }

    #[test]
    fn init_and_run_exit_4_on_the_state_directory_s_line_where_a_written_name_s_lookup_fails() {
        let scratch = Scratch::new("aliased-loop");
        let state = scratch.path().join("state");
        let config = scratch.config(|_| {});
        assert_eq!(command("init", &config).status.code(), Some(0));
        let links = [
            ("status.json", "status.sealed"),
            ("status.sealed", "status.json"),
        ];
        for (name, target) in links {
            std::os::unix::fs::symlink(target, state.join(name)).unwrap();
        }
        let line = format!(
            "kestrike-reconciler: state directory {}: the entry `status.json` could not be compared with the \
             input files: Too many levels of symbolic links (os error 40)\n",
            state.display()
        );
        for name in ["init", "run"] {
            let output = command(name, &config);
            assert_eq!(
                (output.status.code(), stderr(&output)),
                (Some(4), line.clone()),
                "{name}"
            );
            assert!(output.stdout.is_empty(), "{name}: {output:?}");
            for (link, target) in links {
                let stands = fs::read_link(state.join(link)).unwrap();
                assert_eq!(stands, Path::new(target), "{name}: {link}");
            }
        }
    }

    /// `init` and `run` reject an input file inside the state directory before the staging sweep. The staged
    /// watermark ends each command with exit 4 while every input is outside the state directory.
    #[test]
    fn init_and_run_refuse_an_input_file_inside_the_state_directory_ahead_of_a_staged_watermark_they_keep()
     {
        let scratch = Scratch::new("aliased-staged");
        let state = scratch.path().join("state");
        let config = scratch.config(|_| {});
        assert_eq!(command("init", &config).status.code(), Some(0));
        let staged = state.join("watermark.tmp");
        fs::write(&staged, b"a cut watermark").unwrap();
        for name in ["init", "run"] {
            let swept = command(name, &config);
            assert_eq!(swept.status.code(), Some(4), "{name}: {}", stderr(&swept));
        }
        let inside = state.join("status.json");
        scratch.config(|config| config["directory"] = json!(inside));
        fs::rename(scratch.path().join("directory.json"), &inside).unwrap();
        let line = format!(
            "kestrike-reconciler: configuration field \"directory\": its file stands in the state directory {} \
             or is reached through it, which the service writes\n",
            state.display()
        );
        for name in ["init", "run"] {
            let output = command(name, &config);
            assert_eq!(output.status.code(), Some(2), "{name}");
            assert!(output.stdout.is_empty(), "{name}: {output:?}");
            assert_eq!(stderr(&output), line, "{name}");
            assert_eq!(fs::read(&staged).unwrap(), b"a cut watermark", "{name}");
        }
    }

    #[test]
    fn a_refused_command_line_exits_2() {
        let scratch = Scratch::new("command-line");
        let config = scratch.config(|_| {});
        assert_eq!(command("actuate", &config).status.code(), Some(2));
        assert_eq!(binary(&["init".as_ref()]).status.code(), Some(2));
    }

    pub(super) const USAGE: &str = "usage: kestrike-reconciler init --config <file>\n       \
        kestrike-reconciler run --config <file>\n       \
        kestrike-reconciler verdict --config <file>\n       \
        kestrike-reconciler marks <file>\n       \
        kestrike-reconciler check --config <file> --candidate <file> [--prior <file> --prior-sha256 <digest>] \
        [--retire <host>]... [--lost <host>]... [--uncompared]\n       \
        kestrike-reconciler install --config <file> --candidate <file> --sha256 <digest> --lock <file> \
        --directory <file> [--prior <file> --prior-sha256 <digest>] [--retire <host>]... [--lost <host>]... \
        [--uncompared]\n       \
        kestrike-reconciler format-set\n       \
        kestrike-reconciler sealed --config <file> [--field <name>]\n       \
        kestrike-reconciler report --config <file> <report file>\n       \
        kestrike-reconciler running-file [--kept <file>]...\n";

    #[test]
    fn help_prints_the_usage_and_the_guide_s_path_on_standard_output_and_exits_0() {
        let guide = "docs/agents/reconciler.md";
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        assert!(root.join(guide).is_file(), "{guide}");
        for word in ["--help", "-h"] {
            let output = binary(&[word.as_ref()]);
            assert_eq!(output.status.code(), Some(0), "{word}: {output:?}");
            assert!(output.stderr.is_empty(), "{word}: {output:?}");
            assert_eq!(
                String::from_utf8_lossy(&output.stdout),
                format!("{USAGE}guide: {guide} (in the source repository)\n"),
                "{word}"
            );
            let followed = binary(&[word.as_ref(), "init".as_ref()]);
            assert_eq!(followed.status.code(), Some(2), "{word} init");
            assert!(followed.stdout.is_empty(), "{word} init: {followed:?}");
            assert_eq!(
                stderr(&followed),
                format!("kestrike-reconciler: expected no argument after `{word}`\n{USAGE}"),
                "{word} init"
            );
        }
    }

    #[test]
    fn help_exits_1_and_names_the_help_text_where_standard_output_refuses_it() {
        for word in ["--help", "-h"] {
            let refused = Command::new(env!("CARGO_BIN_EXE_kestrike-reconciler"))
                .arg(word)
                .stdout(full())
                .output()
                .unwrap();
            assert_eq!(
                (refused.status.code(), stderr(&refused).as_str()),
                (
                    Some(1),
                    "kestrike-reconciler: the help text: No space left on device (os error 28)\n"
                ),
                "{word}"
            );
        }
    }

    /// The full stream holds the child's `--help` output back, keeping the child alive while the test reads
    /// its limits.
    #[test]
    fn the_program_bounds_its_core_at_one_byte_at_its_entry_under_a_soft_limit_of_zero() {
        let hard = hard_core_limit();
        if hard == 0 {
            println!(
                "skipped: the hard core limit of this process is zero, the state of the hard-zero case"
            );
            return;
        }
        let bound = "1".to_owned();
        let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-reconciler"));
        command.arg("--help").stderr(Stdio::piped());
        let reader = at_a_full_stream(&mut command);
        core_limit_child(&mut command, 0, hard);
        let mut child = command.spawn().unwrap();
        drop(command);
        let until = Instant::now() + Duration::from_secs(10);
        let mut read = core_limit(child.id());
        while read != Some((bound.clone(), bound.clone())) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
            read = core_limit(child.id());
        }
        let waits = child.try_wait().unwrap().is_none();
        let (output, printed) = released(child, reader);
        assert_eq!(
            (read, waits, output.status.code()),
            (Some((bound.clone(), bound)), true, Some(0)),
            "(the soft and hard core limit of the running program, it waits on its stream, its exit)"
        );
        assert!(String::from_utf8_lossy(&printed).ends_with("(in the source repository)\n"));
    }

    #[test]
    fn a_run_says_that_a_hard_core_limit_of_zero_stays_and_no_other_command_does() {
        use std::os::unix::process::ExitStatusExt;
        if raises_a_zero_core_limit() {
            println!("skipped: a child of this process may raise a hard core limit of zero");
            return;
        }
        let scratch = Scratch::new("core-zero-limit");
        let config = scratch.config(|config| config["format"] = json!(1));
        let at_zero = |name: &str| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-reconciler"));
            command.args([name.as_ref(), "--config".as_ref(), config.as_os_str()]);
            core_limit_child(&mut command, 0, 0);
            command
        };
        let control = command("init", &config);
        let refusal = raw_stderr(&control);
        assert_eq!(
            (control.status.code(), refusal.lines().count()),
            (Some(2), 1)
        );
        for name in ["init", "run", "verdict"] {
            let output = at_zero(name).output().unwrap();
            let line = if name == "run" { CORE_AT_ZERO } else { "" };
            assert_eq!(
                (output.status.code(), raw_stderr(&output)),
                (Some(2), format!("{line}{refusal}")),
                "{name}"
            );
        }
        let full = "x".repeat(LIMIT as usize);
        let log = scratch.write("said", &full);
        let at_limit = fs::OpenOptions::new().append(true).open(&log).unwrap();
        let mut limited = at_zero("run");
        limit_child(&mut limited);
        let limited = limited.stderr(at_limit).output().unwrap();
        assert_eq!(
            (limited.status.signal(), limited.status.code()),
            (None, Some(2)),
            "the line's write at the file size limit fails as a write"
        );
        assert_eq!(fs::read_to_string(&log).unwrap(), full);
    }

    /// `verdict` is a command, so the refusal names the missing `--config` and no unknown command, and the
    /// usage names the ten operational commands, each on a line of its own.
    #[test]
    fn verdict_with_no_config_exits_2_with_a_usage_that_names_each_command() {
        let output = binary(&["verdict".as_ref()]);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert_eq!(
            stderr(&output),
            format!("kestrike-reconciler: expected `--config <file>` after the command\n{USAGE}")
        );
    }

    #[test]
    fn version_answers_with_the_build_s_revision_and_the_reconciler_s_formats_ahead_of_every_command()
     {
        use std::os::unix::ffi::OsStrExt;

        use kestrike::failover::rollout::Family;
        use kestrike_reconciler::status;
        let formats = [
            version::reads(Family::ShardRecord),
            version::reads(Family::VolumeRecord),
            version::reads(Family::Census),
            version::reads(Family::Receipt),
            version::both(Family::Watermark),
            version::reads(Family::AttachmentEra),
            "family=Report reads=9-16".to_owned(),
            format!("family=configuration reads={0}-{0}", config::FORMAT),
            "family=directory reads=2-3".to_owned(),
            format!(
                "family=status.json reads=14-{0} writes={0}-{0}",
                status::FORMAT
            ),
            format!("family=status.sealed writes={SCHEMA}-{SCHEMA}"),
        ];
        let answered = |args: &[&std::ffi::OsStr]| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-reconciler"));
            command.env_clear().args(args).output().unwrap()
        };
        let unreadable = std::ffi::OsStr::from_bytes(b"\xff");
        for words in [
            &["--version"][..],
            &["-V"],
            &["version"],
            &["version", "--bogus"],
            &["run", "--config", "--version"],
            &["init", "-V", "--config", "/nonexistent"],
            &["actuate", "--version"],
            &["format-set", "--version"],
        ] {
            let mut args: Vec<&std::ffi::OsStr> = words.iter().map(AsRef::as_ref).collect();
            version::assert_answer("kestrike-reconciler", &formats, &answered(&args), &args);
            args.push(unreadable);
            version::assert_answer("kestrike-reconciler", &formats, &answered(&args), &args);
        }
        for words in [&["run", "version"][..], &["--Version"], &["-v"]] {
            let args: Vec<&std::ffi::OsStr> = words.iter().map(AsRef::as_ref).collect();
            let refused = answered(&args);
            assert_eq!(refused.status.code(), Some(2), "{words:?}");
            assert!(refused.stdout.is_empty(), "{words:?}");
            assert!(
                stderr(&refused).contains("usage: kestrike-reconciler init --config <file>"),
                "{words:?}: {}",
                stderr(&refused)
            );
        }
    }
}

mod marks {
    use super::*;

    const WIDE: &[u8] =
        include_bytes!("../../kestrike/src/storage/store/fixtures/watermark-v3.marks");

    const LISTED: &str = "shard 1: version 7, (g, E) = (5, 2), adopted checkpoint of generation 5: slot 1 \
                          session 21474836482 capture 1 units 4\n\
                          shard 2: version 3, (g, E) = (4, 6)\n\
                          shard 3: version 4, (g, E) = (2, 0)\n\
                          page 1#4: version 9, fence 6\n";

    fn marks(file: &Path) -> Output {
        binary(&["marks".as_ref(), file.as_os_str()])
    }

    fn written(scratch: &Scratch, name: &str, bytes: &[u8]) -> PathBuf {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let path = scratch.path().join(name);
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&path)
            .unwrap();
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .unwrap();
        file.write_all(bytes).unwrap();
        path
    }

    fn listed(scratch: &Scratch, name: &str, bytes: &[u8]) -> (Option<i32>, String, String, bool) {
        let file = written(scratch, name, bytes);
        let output = marks(&file);
        let opening = format!("kestrike-reconciler: file {}: ", file.display());
        let said = stderr(&output);
        let refusal = match said.is_empty() {
            true => String::new(),
            false => said.strip_prefix(&opening).unwrap_or(&said).to_owned(),
        };
        let stands = fs::read(&file).unwrap() == bytes;
        let printed = String::from_utf8(output.stdout).unwrap();
        (output.status.code(), printed, refusal, stands)
    }

    #[test]
    fn marks_prints_the_format_and_each_mark_of_a_file_of_either_format_and_writes_nothing() {
        let scratch = Scratch::new("marks");
        let empty = Watermark::default().encode().unwrap();
        let rows: [(&str, &[u8], String); 3] = [
            ("format 2", MARKED, format!("format 2, marks: 4\n{LISTED}")),
            ("format 3", WIDE, format!("format 3, marks: 4\n{LISTED}")),
            ("no mark", &empty, "format 3, marks: 0\n".to_owned()),
        ];
        for (case, bytes, text) in rows {
            assert_eq!(
                listed(&scratch, "watermark.displaced", bytes),
                (Some(0), text, String::new(), true),
                "(the exit, standard output, standard error, the file holds its bytes): {case}"
            );
        }
    }

    #[test]
    fn marks_exits_2_with_no_line_on_standard_output_for_a_file_it_does_not_read_whole() {
        let scratch = Scratch::new("marks-refused");
        let mut torn = MARKED.to_vec();
        torn[258] ^= 1;
        let (version, digest) = runs::UNREAD_HEADERS[1];
        let undecoded = "does not decode as a watermark\n".to_owned();
        let rows: [(&str, Vec<u8>, String); 4] = [
            ("a changed byte in the last mark's slot", torn, undecoded.clone()),
            ("seventeen bytes of text", b"not a watermark.\n".to_vec(), undecoded.clone()),
            ("a file cut inside its last slot", MARKED[..4159].to_vec(), undecoded),
            (
                "a header of version 4",
                under_header(version, digest),
                "format version 4, this build reads versions 2 and 3; run the binary that wrote it\n".to_owned(),
            ),
        ];
        for (case, bytes, line) in rows {
            assert_eq!(
                listed(&scratch, "watermark", &bytes),
                (Some(2), String::new(), line, true),
                "(the exit, standard output, standard error, the file holds its bytes): {case}"
            );
        }
        let absent = marks(&scratch.path().join("absent"));
        assert_eq!(absent.status.code(), Some(2), "{absent:?}");
        assert!(absent.stdout.is_empty(), "{absent:?}");
        let directory = marks(scratch.path());
        assert_eq!(
            (directory.status.code(), directory.stdout.is_empty()),
            (Some(2), true),
            "{directory:?}"
        );
        let relative = binary(&["marks".as_ref(), "watermark".as_ref()]);
        assert_eq!(
            (relative.status.code(), stderr(&relative).as_str()),
            (
                Some(2),
                "kestrike-reconciler: file watermark: the path is not absolute\n"
            )
        );
        for words in [&["marks"][..], &["marks", "/a", "/b"]] {
            let args: Vec<&std::ffi::OsStr> = words.iter().map(AsRef::as_ref).collect();
            let refused = binary(&args);
            assert_eq!(refused.status.code(), Some(2), "{words:?}");
            assert!(refused.stdout.is_empty(), "{words:?}");
            assert!(
                stderr(&refused)
                    .starts_with("kestrike-reconciler: expected `<file>` after marks\n"),
                "{words:?}: {}",
                stderr(&refused)
            );
        }
    }

    #[test]
    fn marks_exits_1_and_names_the_marks_where_standard_output_refuses_them() {
        let scratch = Scratch::new("marks-full");
        let file = written(&scratch, "watermark", MARKED);
        let full = fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let refused = Command::new(env!("CARGO_BIN_EXE_kestrike-reconciler"))
            .arg("marks")
            .arg(&file)
            .stdout(full)
            .output()
            .unwrap();
        assert_eq!(
            (refused.status.code(), stderr(&refused)),
            (
                Some(1),
                format!(
                    "kestrike-reconciler: file {}: the marks: No space left on device (os error 28)\n",
                    file.display()
                )
            )
        );
    }
}

/// `format-set` through the binary.
mod format_set {
    use super::*;

    /// `kestrike-reconciler format-set` prints the set the program's build declares, under the SHA-256 of its
    /// own file, and exits 0, and the reader of one set, which the inspector's `format-compare` reads its
    /// files through, takes the text back. It reads no configuration: the run is given none, in an
    /// environment that names none, and a `format-set` that loaded one would end 2 as `init`, `run`,
    /// `verdict`, `check` and `install` do with no `--config`; `marks <file>` takes none and ends 0 over a file
    /// it reads whole. A copy that may not read its own file prints no set and ends 2.
    #[test]
    fn format_set_prints_the_reconciler_s_set_and_reads_no_configuration() {
        let reconciler: &Path = env!("CARGO_BIN_EXE_kestrike-reconciler").as_ref();
        format_set_word::printed_set(reconciler, "kestrike-reconciler");
        format_set_word::an_unread_executable_prints_no_set(reconciler, "kestrike-reconciler");
    }

    /// `format-set` takes no argument: with a configuration named behind it the command line is refused with
    /// exit 2, the refusal and the usage on standard error and no set, and the named file is not read, so the
    /// refusal is the same for a file that does not exist. A word behind `format-set` other than `--version`
    /// and `-V`, which answer the version, ends 2 where the refusal cannot be written as well, on a device
    /// that takes no byte and at the process's file size limit, where no signal ends the run. The word
    /// `build` is an unknown command, with exit 2 and no set: a reconciler that answered it with its set
    /// would print one.
    #[test]
    fn format_set_with_a_configuration_behind_it_exits_2_with_the_usage_and_no_set() {
        format_set_refusal::ends_2_where_standard_error_takes_no_byte(
            env!("CARGO_BIN_EXE_kestrike-reconciler").as_ref(),
        );
        let output = command("format-set", Path::new("/nonexistent/config.json"));
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert_eq!(
            stderr(&output),
            "kestrike-reconciler: `format-set` takes no argument\n\
             usage: kestrike-reconciler init --config <file>\n       \
             kestrike-reconciler run --config <file>\n       \
             kestrike-reconciler verdict --config <file>\n       \
             kestrike-reconciler marks <file>\n       \
             kestrike-reconciler check --config <file> --candidate <file> [--prior <file> --prior-sha256 \
             <digest>] [--retire <host>]... [--lost <host>]... [--uncompared]\n       \
             kestrike-reconciler install --config <file> --candidate <file> --sha256 <digest> --lock <file> \
             --directory <file> [--prior <file> --prior-sha256 <digest>] [--retire <host>]... \
             [--lost <host>]... [--uncompared]\n       \
             kestrike-reconciler format-set\n       \
             kestrike-reconciler sealed --config <file> [--field <name>]\n       \
             kestrike-reconciler report --config <file> <report file>\n       \
             kestrike-reconciler running-file [--kept <file>]...\n"
        );
        let unknown = binary(&["build".as_ref()]);
        assert_eq!(unknown.status.code(), Some(2));
        assert!(unknown.stdout.is_empty());
        assert!(
            stderr(&unknown).starts_with("kestrike-reconciler: unknown command \"build\"\n"),
            "{}",
            stderr(&unknown)
        );
    }
}

mod check {
    use super::*;

    fn check(config: &Path, candidate: &Path, prior: Option<&Path>) -> Output {
        let digest = prior.map(sha256sum).unwrap_or_default();
        let mut args: Vec<&std::ffi::OsStr> = vec!["check".as_ref(), "--config".as_ref()];
        args.extend([config.as_os_str(), "--candidate".as_ref()]);
        args.push(candidate.as_os_str());
        if let Some(prior) = prior {
            args.extend(["--prior".as_ref(), prior.as_os_str()]);
            args.push("--prior-sha256".as_ref());
            args.push(digest.as_ref());
        }
        binary(&args)
    }

    fn written(scratch: &Scratch, name: &str, edit: impl FnOnce(&mut Value)) -> PathBuf {
        let mut directory: Value = serde_json::from_str(fixture::DIRECTORY).unwrap();
        edit(&mut directory);
        scratch.write(name, &directory.to_string())
    }

    #[test]
    fn check_exits_0_for_a_successor_and_2_for_a_refused_candidate_and_writes_nothing() {
        let scratch = Scratch::new("check");
        let config = scratch.config(|_| {});
        let current = scratch.path().join("directory.json");
        let kept = written(&scratch, "kept.json", |d| d["zone_hold"] = json!(true));
        let next = written(&scratch, "candidate.json", |directory| {
            directory["version"] = json!(2);
            directory["zone_hold"] = json!(true);
        });
        let entries = || {
            let read = |name: std::ffi::OsString| fs::read(scratch.path().join(&name)).unwrap();
            let listed = fs::read_dir(scratch.path()).unwrap();
            let mut files: Vec<_> = listed
                .map(|entry| entry.unwrap().file_name())
                .map(|name| (name.clone(), read(name)))
                .collect();
            files.sort();
            files
        };
        let before = entries();
        let digest = sha256sum(&next);
        let line = |compared: &Path, phrases: &str| {
            format!(
                "kestrike-reconciler: candidate {next}: zone 1; a loop that last admitted directory file {} admits \
                 it: {phrases}\nkestrike-reconciler: candidate {next}: SHA-256 of its bytes {digest}\n",
                compared.display(),
                next = next.display()
            )
        };
        let admitted = check(&config, &next, None);
        assert_eq!(admitted.status.code(), Some(0), "{}", stderr(&admitted));
        assert_eq!(
            String::from_utf8_lossy(&admitted.stdout),
            line(
                &current,
                "version 1 -> 2; zone_hold false -> true; 2 of at most 4096 hosts listed"
            )
        );
        assert!(admitted.stderr.is_empty(), "{}", stderr(&admitted));

        let over_kept = check(&config, &next, Some(&kept));
        assert_eq!(over_kept.status.code(), Some(2), "{over_kept:?}");
        assert!(over_kept.stdout.is_empty(), "{over_kept:?}");
        assert_eq!(
            stderr(&over_kept),
            format!(
                "kestrike-reconciler: candidate {}: refused: `--prior` takes the copy of the directory that the \
                 running loop holds while it refuses its directory file, and the status document {} is absent\n",
                next.display(),
                scratch.path().join("state").join("status.json").display()
            )
        );

        let refused = check(&config, &kept, None);
        assert_eq!(refused.status.code(), Some(2));
        assert!(refused.stdout.is_empty(), "{refused:?}");
        assert_eq!(
            stderr(&refused),
            format!(
                "kestrike-reconciler: candidate {}: refused by succession (Version) over directory file {}; the \
                 loop admits that listing and its report and request keys at its `version`, or a higher \
                 `version` that keeps every host it listed, with its instance and zone, and every retired host \
                 retired\n",
                kept.display(),
                current.display()
            )
        );
        assert!(
            entries() == before,
            "an entry of the scratch directory changed"
        );
        assert!(!scratch.path().join("state").exists());
    }

    const EXAMPLE_PATHS: [(&str, &str); 3] = [
        ("\"/var/lib/kestrike-reconciler\"", "\"@DIR@/state\""),
        (
            "\"/etc/kestrike-reconciler/directory/directory.json\"",
            "\"@DIR@/directory.json\"",
        ),
        (
            "\"/etc/kestrike-reconciler/status.key\"",
            "\"@DIR@/status.key\"",
        ),
    ];

    /// Returns, in the guide's order, the lines between each line `` ```json `` and the next line `` ``` ``, or
    /// the end of `guide` where no such line follows.
    fn json_blocks(guide: &str) -> Vec<String> {
        let mut blocks = Vec::new();
        let mut lines = guide.lines();
        while let Some(line) = lines.next() {
            if line == "```json" {
                let body: Vec<&str> = lines.by_ref().take_while(|line| *line != "```").collect();
                blocks.push(body.join("\n"));
            }
        }
        blocks
    }

    #[test]
    fn the_guide_s_example_files_pass_check_as_a_first_file_and_init_loads_them() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let guide = fs::read_to_string(root.join("docs/agents/reconciler.md")).unwrap();
        let blocks = json_blocks(&guide);
        let [config, directory] = blocks.as_slice() else {
            panic!(
                "the guide holds {} `json` blocks, and its examples are two: the configuration file and the \
                 directory file",
                blocks.len()
            );
        };
        let mut config = config.clone();
        for (named, placed) in EXAMPLE_PATHS {
            assert_eq!(config.matches(named).count(), 1, "{named}");
            config = config.replace(named, placed);
        }
        let scratch = Scratch::new("guide-examples");
        let config = scratch.write("config.json", &config);
        let candidate = scratch.write("directory.json.new", directory);
        let configured = scratch.path().join("directory.json");

        let checked = check(&config, &candidate, None);
        assert_eq!(checked.status.code(), Some(0), "{}", stderr(&checked));
        assert!(checked.stderr.is_empty(), "{}", stderr(&checked));
        let first = format!(
            "kestrike-reconciler: candidate {}: zone 1; no directory file stands at {}, so the candidate is compared \
             with no earlier directory and passes the directory file's checks: version 1; zone_hold false; \
             host_roles_max 10;",
            candidate.display(),
            configured.display()
        );
        let printed = String::from_utf8_lossy(&checked.stdout).into_owned();
        assert!(printed.starts_with(&first), "{printed}");

        scratch.write("directory.json", directory);
        scratch.write("status.key", fixture::STATUS_KEY);
        let init = command("init", &config);
        assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
        assert!(init.stderr.is_empty(), "{}", stderr(&init));
        assert!(scratch.path().join("state/watermark").is_file());
    }

    #[test]
    fn check_counts_the_disks_of_format_3_and_exits_2_for_a_list_under_format_2() {
        let scratch = Scratch::new("check-disks");
        let config = scratch.config(|_| {});
        let listed = |format: u64| {
            move |directory: &mut Value| {
                directory["format"] = json!(format);
                directory["version"] = json!(2);
                directory["disks"] = json!([
                    { "host": 11, "volume": "vol-0a", "reach": "instance", "units": 8 },
                    { "host": 12, "volume": "vol-0b", "reach": "attached", "units": 9 },
                ]);
            }
        };
        let next = written(&scratch, "candidate.json", listed(3));
        let admitted = check(&config, &next, None);
        assert_eq!(admitted.status.code(), Some(0), "{}", stderr(&admitted));
        assert_eq!(
            String::from_utf8_lossy(&admitted.stdout),
            format!(
                "kestrike-reconciler: candidate {}: zone 1; disks listed: 2; a loop that last admitted directory file {} \
                 admits it: version 1 -> 2; disk vol-0a added, host 11, reach instance, units 8; disk vol-0b \
                 added, host 12, reach attached, units 9; 2 of at most 4096 hosts listed\n\
                 kestrike-reconciler: candidate {}: SHA-256 of its bytes {}\n",
                next.display(),
                scratch.path().join("directory.json").display(),
                next.display(),
                sha256sum(&next)
            )
        );
        let next = written(&scratch, "candidate.json", listed(2));
        let refused = check(&config, &next, None);
        assert_eq!(refused.status.code(), Some(2));
        assert!(refused.stdout.is_empty(), "{refused:?}");
        assert_eq!(
            stderr(&refused),
            format!(
                "kestrike-reconciler: candidate {}: failed a check of the directory file: `disks` in a file of \
                 format 2: raise `format` to 3 once every loop of the zone runs a build that reads format 3\n",
                next.display()
            )
        );
    }

    #[test]
    fn check_exits_1_and_names_standard_output_where_the_stream_refuses_its_report() {
        let scratch = Scratch::new("check-refused");
        let config = scratch.config(|_| {});
        let next = written(&scratch, "candidate.json", |directory| {
            directory["version"] = json!(2);
            directory["zone_hold"] = json!(true);
        });
        let read = check(&config, &next, None);
        assert_eq!(read.status.code(), Some(0), "{}", stderr(&read));
        assert_eq!(String::from_utf8_lossy(&read.stdout).lines().count(), 2);
        let start = || {
            let mut start = Command::new(env!("CARGO_BIN_EXE_kestrike-reconciler"));
            start.args(["check".as_ref(), "--config".as_ref(), config.as_os_str()]);
            start.args(["--candidate".as_ref(), next.as_os_str()]);
            start
        };
        let mut closed = start();
        // SAFETY: the hook calls the async-signal-safe `close` between fork and exec.
        unsafe {
            use std::os::unix::process::CommandExt;
            closed.pre_exec(|| match libc::close(1) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            });
        }
        let closed = closed.output().unwrap();
        assert_eq!(
            (closed.status.code(), stderr(&closed).as_str()),
            (Some(0), ""),
            "the runtime opens a closed descriptor 1 on the null device, which takes the report"
        );
        let line = |error: &str| format!("kestrike-reconciler: standard output: {error}\n");
        for (name, stream, error) in refusing() {
            let refused = start().stdout(stream).output().unwrap();
            assert_eq!(
                (refused.status.code(), stderr(&refused)),
                (Some(1), line(&error)),
                "{name}"
            );
        }
        let report = scratch.write("report", &"x".repeat(LIMIT as usize));
        let at_limit = fs::OpenOptions::new().append(true).open(report).unwrap();
        let mut limited = start();
        limit_child(&mut limited);
        let limited = limited.stdout(at_limit).output().unwrap();
        let too_large = std::io::Error::from_raw_os_error(libc::EFBIG).to_string();
        assert_eq!(
            (limited.status.code(), stderr(&limited)),
            (Some(1), line(&too_large)),
            "a file at the file size limit, with SIGXFSZ at its default action at the start"
        );
    }

    type Edit<'a> = &'a dyn Fn(&mut Value);

    fn publish(scratch: &Scratch, read: &Value, held: &Value, age_us: u64) {
        use std::io::Write;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let state = scratch.path().join("state");
        if !state.exists() {
            fs::DirBuilder::new().mode(0o700).create(&state).unwrap();
        }
        let document = json!({
            "format": 14, "zone": 1, "tick": 9, "observed_at_us": wall_us() - age_us,
            "run": { "invocation": null, "directory": scratch.path().join("directory.json") },
            "directory_version": null, "directory_read": read, "directory_held": held,
        });
        let staged = state.join(".status.json.case");
        let _ = fs::remove_file(&staged);
        let mut options = fs::OpenOptions::new();
        let mut file = (options.write(true).create_new(true).mode(0o600))
            .open(&staged)
            .unwrap();
        file.write_all(document.to_string().as_bytes()).unwrap();
        fs::rename(&staged, state.join("status.json")).unwrap();
    }

    #[test]
    fn a_repair_ends_at_2_by_name_for_each_wrong_base_and_at_0_for_the_one_the_loop_holds() {
        let scratch = Scratch::new("check-bases");
        let config = scratch.config(|_| {});
        let document = scratch.path().join("state").join("status.json");
        let older = written(&scratch, "directory.json.kept.older", |d| {
            d["version"] = json!(4);
        });
        let held = written(&scratch, "directory.json.kept.held", |d| {
            d["version"] = json!(5);
        });
        let installed = |d: &mut Value| {
            d["version"] = json!(6);
            d["zone_hold"] = json!(true);
        };
        let stands = scratch.directory(installed);
        let of_refused = written(&scratch, "directory.json.kept.refused", installed);
        let repair = written(&scratch, "candidate.json", |d| d["version"] = json!(7));
        let refusal =
            json!({ "outcome": "refused", "check": "Disks", "sha256": sha256sum(&stands) });
        let held_digest = sha256sum(&held);
        let loop_holds = json!({ "version": 5, "sha256": held_digest });
        let opens = format!(
            "kestrike-reconciler: candidate {}: refused: `--prior` takes the copy of the directory that the \
             running loop holds while it refuses its directory file, and the status document {} ",
            repair.display(),
            document.display()
        );
        publish(&scratch, &refusal, &loop_holds, 0);
        let control = check(&config, &repair, Some(&held));
        assert_eq!(control.status.code(), Some(0), "{}", stderr(&control));
        let line = format!(
            "kestrike-reconciler: candidate {}: zone 1; a loop that last admitted directory file {} admits it: \
             version 5 -> 7; the version alone changed; 2 of at most 4096 hosts listed\n",
            repair.display(),
            held.display()
        );
        let printed = String::from_utf8_lossy(&control.stdout).into_owned();
        assert!(printed.starts_with(&line), "{printed}");
        for wrong in [&older, &of_refused] {
            let refused = check(&config, &repair, Some(wrong));
            let line = format!(
                "{opens}reads `refused` and its loop holds version 5, SHA-256 {held_digest}; the bytes of {} have \
                 SHA-256 {}\n",
                wrong.display(),
                sha256sum(wrong)
            );
            assert_eq!((refused.status.code(), stderr(&refused)), (Some(2), line));
            assert!(refused.stdout.is_empty(), "{refused:?}");
        }
        let before = json!({ "outcome": "refused", "check": "Disks", "sha256": "e".repeat(64) });
        publish(&scratch, &before, &loop_holds, 0);
        let earlier = check(&config, &repair, Some(&held));
        let line = format!(
            "kestrike-reconciler: candidate {}: refused: `--prior` takes the copy of the directory that the \
             running loop holds while it refuses its directory file, and the tick of the status document {} \
             refused bytes of SHA-256 {}, and {} holds bytes of SHA-256 {}; a document of a later tick reads the \
             file as it stands\n",
            repair.display(),
            document.display(),
            "e".repeat(64),
            stands.display(),
            sha256sum(&stands)
        );
        assert_eq!((earlier.status.code(), stderr(&earlier)), (Some(2), line));
        publish(&scratch, &refusal, &loop_holds, 31_000_000);
        let late = check(&config, &repair, Some(&held));
        assert_eq!(late.status.code(), Some(2), "{late:?}");
        let line = stderr(&late);
        assert!(line.starts_with(&format!("{opens}is late: ")), "{line}");
        assert!(
            line.ends_with(
                "a document counts for 3 tick periods (30000000 us) behind its tick's start\n"
            ),
            "{line}"
        );
        let admitted = json!({ "outcome": "admitted", "version": 5 });
        fs::copy(&held, &stands).unwrap();
        publish(&scratch, &admitted, &loop_holds, 0);
        let healthy = check(&config, &repair, Some(&of_refused));
        assert_eq!(healthy.status.code(), Some(2), "{healthy:?}");
        let line = stderr(&healthy);
        let names = format!(
            "{opens}reads `admitted` and its loop holds version 5, SHA-256 {held_digest}; "
        );
        assert!(line.starts_with(&names), "{line}");

        let failing = scratch.directory(|d| {
            d["version"] = json!(6);
            d["hosts"][1]["instance"] = json!("i-0000000000000000b");
        });
        let uncompared = |edit: &dyn Fn(&mut Value)| {
            let fix = written(&scratch, "candidate.json", |d| {
                d["version"] = json!(7);
                edit(d);
            });
            let mut args: Vec<&std::ffi::OsStr> = vec!["check".as_ref(), "--config".as_ref()];
            args.extend([config.as_os_str(), "--candidate".as_ref(), fix.as_os_str()]);
            args.push("--uncompared".as_ref());
            binary(&args)
        };
        let control = uncompared(&|_| {});
        assert_eq!(control.status.code(), Some(0), "{}", stderr(&control));
        let rule = format!(
            "kestrike-reconciler: candidate {}: refused: under `--uncompared` a candidate keeps every host and every \
             shard that directory file {} lists, with its row and its keys, and the file's `zone_hold` and \
             `host_roles_max`, and changes only what the file's error names; ",
            repair.display(),
            failing.display()
        );
        let error = "; the error reads: refused: DuplicateInstance(Host(12)): host 12 names the instance of a \
                     lower-numbered host\n";
        let rows: [(Edit<'_>, &str); 2] = [
            (
                &|d| {
                    d["hosts"][0]["instance"] = json!("i-0000000000000000c");
                    d["hosts"][1]["instance"] = json!("i-0000000000000000b");
                },
                "it changes the instance of host 11",
            ),
            (
                &|d| {
                    for list in ["hosts", "report_keys", "request_keys"] {
                        d[list].as_array_mut().unwrap().pop();
                    }
                },
                "it leaves out host 12",
            ),
        ];
        for (edit, names) in rows {
            let refused = uncompared(edit);
            assert_eq!(
                (refused.status.code(), stderr(&refused)),
                (Some(2), format!("{rule}{names}{error}"))
            );
        }
        let unraised = uncompared(&|d| d["version"] = json!(6));
        let line = format!(
            "kestrike-reconciler: candidate {}: refused: it has version 6, and a repair takes a version above 6, \
             the version of directory file {}, which it replaces\n",
            repair.display(),
            failing.display()
        );
        assert_eq!((unraised.status.code(), stderr(&unraised)), (Some(2), line));
    }

    #[test]
    fn check_without_a_candidate_exits_2_with_the_usage() {
        let scratch = Scratch::new("check-usage");
        let config = scratch.config(|_| {});
        let usage = "kestrike-reconciler: expected `--config <file> --candidate <file>` and then optional \
                     `--prior <file> --prior-sha256 <digest>`, `--retire <host>` for each host the edit \
                     retires, `--lost <host>` beside it for each such host that the compared directory does \
                     not list `draining`, and `--uncompared`, which excludes `--prior` after check\n\
                     usage: kestrike-reconciler init --config <file>\n       \
                     kestrike-reconciler run --config <file>\n       \
                     kestrike-reconciler verdict --config <file>\n       \
                     kestrike-reconciler marks <file>\n       \
                     kestrike-reconciler check --config <file> --candidate <file> [--prior <file> \
                     --prior-sha256 <digest>] [--retire <host>]... [--lost <host>]... [--uncompared]\n       \
                     kestrike-reconciler install --config <file> --candidate <file> --sha256 <digest> --lock \
                     <file> --directory <file> [--prior <file> --prior-sha256 <digest>] [--retire <host>]... \
                     [--lost <host>]... [--uncompared]\n       \
                     kestrike-reconciler format-set\n       \
                     kestrike-reconciler sealed --config <file> [--field <name>]\n       \
                     kestrike-reconciler report --config <file> <report file>\n       \
                     kestrike-reconciler running-file [--kept <file>]...\n";
        let candidate = scratch.path().join("directory.json");
        let (config, candidate) = (config.as_os_str(), candidate.as_os_str());
        let head: [&std::ffi::OsStr; 3] = ["check".as_ref(), "--config".as_ref(), config];
        let tails: [&[&std::ffi::OsStr]; 3] = [
            &[],
            &["--directory".as_ref(), candidate],
            &["--candidate".as_ref(), candidate, "--prior".as_ref()],
        ];
        for tail in tails {
            let output = binary(&[&head[..], tail].concat());
            assert_eq!(output.status.code(), Some(2), "{tail:?}");
            assert!(output.stdout.is_empty(), "{tail:?}");
            assert_eq!(stderr(&output), usage, "{tail:?}");
        }
    }
}

mod install {
    use std::os::unix::process::ExitStatusExt;

    use kestrike_reconciler::check::Words;
    use kestrike_reconciler::install::{Name, Order, Placing, Real, Step, install};

    use super::*;

    const NEW: &str = "directory.json.new";

    struct Staged {
        scenario: String,
        scratch: PathBuf,
    }

    fn end() -> ! {
        // SAFETY: `kill` takes this process's own id and a valid signal number.
        unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
        unreachable!("SIGKILL ends the process");
    }

    impl Staged {
        fn at(&self, point: &str) {
            if self.scenario == format!("kill {point}") {
                end();
            }
        }
    }

    impl Placing for Staged {
        fn sync(&mut self, file: &fs::File, step: Step) -> std::io::Result<()> {
            if (self.scenario.as_str(), step) == ("pause", Step::New) {
                fs::write(self.scratch.join("paused"), "").unwrap();
                let until = Instant::now() + Duration::from_secs(60);
                while !self.scratch.join("go").exists() {
                    assert!(Instant::now() < until, "no go within 60 s");
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            self.at(&format!("ahead of sync {step:?}"));
            Real.sync(file, step)?;
            self.at(&format!("behind sync {step:?}"));
            Ok(())
        }

        fn link(
            &mut self,
            file: &fs::File,
            directory: &fs::File,
            name: &std::ffi::OsStr,
            kind: Name,
        ) -> std::io::Result<()> {
            self.at(&format!("ahead of link {kind:?}"));
            Real.link(file, directory, name, kind)?;
            self.at(&format!("behind link {kind:?}"));
            Ok(())
        }

        fn rename(
            &mut self,
            directory: &fs::File,
            from: &std::ffi::OsStr,
            to: &std::ffi::OsStr,
        ) -> std::io::Result<()> {
            self.at("ahead of rename");
            Real.rename(directory, from, to)
        }
    }

    #[test]
    fn child() {
        let words: Vec<String> = std::env::args().collect();
        let selected = ["install::child", "--exact"].map(|word| words.iter().any(|w| w == word));
        let Some(scratch) = std::env::var_os(CHILD).map(PathBuf::from) else {
            return;
        };
        if selected != [true, true] {
            return;
        }
        let scenario = std::env::var(SCENARIO).unwrap();
        let digest = fs::read_to_string(scratch.join("digest")).unwrap();
        let order = Order {
            config: &scratch.join("config.json"),
            candidate: &scratch.join(NEW),
            sha256: &digest,
            lock: &scratch.join("lock"),
            directory: &scratch.join("directory.json"),
            words: &Words::default(),
        };
        let mut placing = Staged { scenario, scratch };
        let code = match install(&order, &mut placing) {
            Ok(_) => 0,
            Err(stopped) => i32::from(stopped.code()),
        };
        std::process::exit(code);
    }

    fn start(scratch: &Scratch, scenario: &str, stdin: Stdio) -> ServiceChild {
        let exact = [
            "install::child",
            "--exact",
            "--nocapture",
            "--test-threads",
            "1",
        ];
        let child = Command::new(std::env::current_exe().unwrap())
            .args(exact)
            .env(CHILD, scratch.path())
            .env(SCENARIO, scenario)
            .stdin(stdin)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        ServiceChild(child)
    }

    fn ended(child: &mut ServiceChild) -> std::process::ExitStatus {
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(status) = child.0.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < until, "the child did not end within 60 s");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn text(edit: &dyn Fn(&mut Value)) -> String {
        let mut directory: Value = serde_json::from_str(fixture::DIRECTORY).unwrap();
        edit(&mut directory);
        directory.to_string()
    }

    fn raised(directory: &mut Value) {
        directory["version"] = json!(2);
        directory["zone_hold"] = json!(true);
    }

    struct Site {
        scratch: Scratch,
        config: PathBuf,
        configured: PathBuf,
        lock: PathBuf,
    }

    fn site(name: &str) -> Site {
        let scratch = Scratch::new(name);
        let config = scratch.config(|_| {});
        let configured = scratch.path().join("directory.json");
        let lock = scratch.write("lock", "");
        Site {
            scratch,
            config,
            configured,
            lock,
        }
    }

    impl Site {
        fn words<'a>(&'a self, command: &'a str, candidate: &'a Path) -> Vec<&'a std::ffi::OsStr> {
            let mut args: Vec<&std::ffi::OsStr> = vec![command.as_ref(), "--config".as_ref()];
            args.extend([self.config.as_os_str(), "--candidate".as_ref()]);
            args.push(candidate.as_os_str());
            args
        }

        fn check(&self, candidate: &Path, tail: &[&str]) -> Output {
            let mut args = self.words("check", candidate);
            args.extend(tail.iter().map(std::ffi::OsStr::new));
            binary(&args)
        }

        fn command(&self, candidate: &Path, digest: &str) -> Command {
            let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-reconciler"));
            command.args(self.words("install", candidate));
            command.args(["--sha256", digest, "--lock"]).arg(&self.lock);
            command.arg("--directory").arg(&self.configured);
            command.stdin(Stdio::null());
            command
        }

        fn install(&self, candidate: &Path, digest: &str) -> Output {
            self.command(candidate, digest).output().unwrap()
        }

        fn stood(&self) -> String {
            format!(
                "nothing was put in place, so {} holds what it held\n",
                self.configured.display()
            )
        }

        fn kept(&self, attempt: u32) -> String {
            let digest = sha256sum(&self.configured);
            let numbered = match attempt {
                0 => String::new(),
                _ => format!(".{attempt}"),
            };
            format!(
                "{}.kept.{}{numbered}",
                self.configured.display(),
                &digest[..8]
            )
        }

        fn names(&self) -> Vec<String> {
            let listed = fs::read_dir(self.scratch.path()).unwrap();
            let mut names: Vec<String> = listed
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    fn out(output: &Output) -> String {
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    #[test]
    fn install_prints_check_s_line_and_what_it_did_and_the_candidate_s_digest_is_check_s() {
        let site = site("install");
        let next = site.scratch.write(NEW, &text(&raised));
        let former = fs::read(&site.configured).unwrap();
        let (kept, was) = (site.kept(0), sha256sum(&site.configured));
        let digest = sha256sum(&next);
        let checked = site.check(&next, &[]);
        assert_eq!(checked.status.code(), Some(0), "{}", stderr(&checked));
        let lines = out(&checked);
        let (line, digest_line) = lines.trim_end().split_once('\n').unwrap();
        let named = format!("kestrike-reconciler: candidate {}: ", next.display());
        assert_eq!(digest_line, format!("{named}SHA-256 of its bytes {digest}"));
        let mut umasked = Command::new("sh");
        let masked = "umask 277 && exec \"$@\"";
        umasked
            .args(["-c", masked, "sh"])
            .arg(env!("CARGO_BIN_EXE_kestrike-reconciler"));
        umasked.args(site.command(&next, &digest).get_args());
        let installed = umasked.stdin(Stdio::null()).output().unwrap();
        assert_eq!(installed.status.code(), Some(0), "{}", stderr(&installed));
        assert!(installed.stderr.is_empty(), "{}", stderr(&installed));
        assert_eq!(
            out(&installed),
            format!(
                "{line}\n{named}installed as directory file {}, SHA-256 of its bytes {digest}; the former file \
                 stands as {kept}, SHA-256 of its bytes {was}\n",
                site.configured.display()
            )
        );
        assert_eq!(sha256sum(&site.configured), digest);
        assert_eq!(fs::read(&kept).unwrap(), former);
        for path in [Path::new(&kept), site.configured.as_path()] {
            let mode = fs::metadata(path).unwrap().mode() & 0o7777;
            assert_eq!(mode, 0o600, "{} under a umask of 277", path.display());
        }
        assert_eq!(
            sha256sum(&next),
            digest,
            "the candidate stays for the caller to remove"
        );
        assert!(!site.scratch.path().join("state").exists());
        let again = site.install(&next, &digest);
        assert_eq!(again.status.code(), Some(0), "{}", stderr(&again));
        assert!(
            out(&again).contains(" admits it: it repeats version 2, "),
            "{}",
            out(&again)
        );
    }

    #[test]
    fn install_exits_1_naming_standard_output_and_what_it_installed_where_the_stream_refuses_its_report()
     {
        for (name, stream, error) in refusing() {
            let site = site(&format!("install-refused-{name}"));
            let next = site.scratch.write(NEW, &text(&raised));
            let former = fs::read(&site.configured).unwrap();
            let (kept, was) = (site.kept(0), sha256sum(&site.configured));
            let digest = sha256sum(&next);
            let refused = (site.command(&next, &digest).stdout(stream).output()).unwrap();
            let line = format!(
                "kestrike-reconciler: standard output: {error}; candidate {}: installed as directory file {}, \
                 SHA-256 of its bytes {digest}; the former file stands as {kept}, SHA-256 of its bytes {was}\n",
                next.display(),
                site.configured.display()
            );
            assert_eq!(
                (refused.status.code(), stderr(&refused)),
                (Some(1), line),
                "{name}"
            );
            assert_eq!(sha256sum(&site.configured), digest, "{name}");
            assert_eq!(fs::read(&kept).unwrap(), former, "{name}");
        }
    }

    #[test]
    fn of_two_installs_at_once_one_goes_through_and_the_other_ends_at_a_lock() {
        for handed in [false, true] {
            let site = site("install-pair");
            let first = site.scratch.write(NEW, &text(&raised));
            site.scratch.write("digest", &sha256sum(&first));
            let former = fs::read(&site.configured).unwrap();
            let held = fs::OpenOptions::new()
                .append(true)
                .open(&site.lock)
                .unwrap();
            let stdin = || match handed {
                true => Stdio::from(held.try_clone().unwrap()),
                false => Stdio::null(),
            };
            if handed {
                held.try_lock().unwrap();
            }
            let mut child = start(&site.scratch, "pause", stdin());
            let paused = site.scratch.path().join("paused");
            let until = Instant::now() + Duration::from_secs(60);
            while !paused.exists() {
                assert!(
                    Instant::now() < until && child.running(),
                    "the child never paused"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            let other = text(&|directory| {
                directory["version"] = json!(2);
                directory["host_roles_max"] = json!(11);
            });
            let second = site.scratch.write("directory.json.new.second", &other);
            let digest = sha256sum(&second);
            let locked = site
                .command(&second, &digest)
                .stdin(stdin())
                .output()
                .unwrap();
            assert_eq!(
                locked.status.code(),
                Some(6),
                "{handed}: {}",
                stderr(&locked)
            );
            assert!(locked.stdout.is_empty());
            let lock = match handed {
                true => site.scratch.path(),
                false => site.lock.as_path(),
            };
            assert_eq!(
                stderr(&locked),
                format!(
                    "kestrike-reconciler: candidate {}: another process holds the lock on {}; {}",
                    second.display(),
                    lock.display(),
                    site.stood()
                ),
                "{handed}"
            );
            assert_eq!(fs::read(&site.configured).unwrap(), former);
            site.scratch.write("go", "");
            assert_eq!(ended(&mut child).code(), Some(0));
            let installed = fs::read_to_string(site.scratch.path().join("digest")).unwrap();
            assert_eq!(sha256sum(&site.configured), installed);
            let late = site
                .command(&second, &digest)
                .stdin(stdin())
                .output()
                .unwrap();
            assert_eq!(late.status.code(), Some(2), "{}", stderr(&late));
            let refusal = ": refused by succession (Version) over directory file ";
            assert!(stderr(&late).contains(refusal), "{}", stderr(&late));
            assert!(stderr(&late).ends_with(&site.stood()), "{}", stderr(&late));
        }
    }

    #[test]
    fn a_kill_up_to_the_rename_leaves_the_former_file_and_one_behind_it_the_new_file_each_whole() {
        let cuts = [
            ("kill behind link Kept", false),
            ("kill ahead of link Stage", false),
            ("kill ahead of rename", false),
            ("kill ahead of sync Placed", true),
            ("kill behind sync Placed", true),
        ];
        for (scenario, placed) in cuts {
            let site = site("install-kill");
            let next = site.scratch.write(NEW, &text(&raised));
            let digest = sha256sum(&next);
            site.scratch.write("digest", &digest);
            let former = fs::read(&site.configured).unwrap();
            let kept = site.kept(0);
            let mut expected = site.names();
            let mut child = start(&site.scratch, scenario, Stdio::null());
            let pid = child.0.id();
            assert_eq!(
                ended(&mut child).signal(),
                Some(libc::SIGKILL),
                "{scenario}"
            );
            let standing = fs::read(&site.configured).unwrap();
            let whole = match placed {
                true => fs::read(&next).unwrap(),
                false => former.clone(),
            };
            assert!(
                standing == whole,
                "{scenario}: the file at the configured name"
            );
            assert_eq!(fs::read(&kept).unwrap(), former, "{scenario}");
            expected.push(
                Path::new(&kept)
                    .file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_owned(),
            );
            let stage = format!("directory.json.install.{pid}");
            if scenario == "kill ahead of rename" {
                let left = site.scratch.path().join(&stage);
                assert_eq!(
                    sha256sum(&left),
                    digest,
                    "{scenario}: the stage holds the new file whole"
                );
                assert_eq!(fs::metadata(&left).unwrap().mode() & 0o7777, 0o600);
                expected.push(stage);
            }
            expected.sort();
            assert_eq!(
                site.names(),
                expected,
                "{scenario}: the entries behind the kill"
            );
            let again = site.install(&next, &digest);
            assert_eq!(
                again.status.code(),
                Some(0),
                "{scenario}: {}",
                stderr(&again)
            );
            let line = match placed {
                true => " admits it: it repeats version 2, ",
                false => {
                    " admits it: version 1 -> 2; zone_hold false -> true; 2 of at most 4096 hosts listed\n"
                }
            };
            assert!(out(&again).contains(line), "{scenario}: {}", out(&again));
            assert_eq!(sha256sum(&site.configured), digest, "{scenario}");
            assert_eq!(fs::read(&kept).unwrap(), former, "{scenario}");
        }
    }

    #[test]
    fn a_caller_that_holds_the_lock_hands_it_to_install_as_standard_input_and_keeps_it() {
        let site = site("install-handed");
        let next = site.scratch.write(NEW, &text(&raised));
        let digest = sha256sum(&next);
        let held = fs::OpenOptions::new()
            .append(true)
            .open(&site.lock)
            .unwrap();
        held.try_lock().unwrap();
        let apart = site.install(&next, &digest);
        assert_eq!(apart.status.code(), Some(6), "{}", stderr(&apart));
        let other = site.scratch.write("other", "");
        let mut stray = site.command(&next, &digest);
        stray.stdin(Stdio::from(fs::File::open(&other).unwrap()));
        let stray = stray.output().unwrap();
        assert_eq!(
            stray.status.code(),
            Some(6),
            "another regular file on standard input"
        );
        let mut handed = site.command(&next, &digest);
        handed.stdin(Stdio::from(held.try_clone().unwrap()));
        let installed = handed.output().unwrap();
        assert_eq!(installed.status.code(), Some(0), "{}", stderr(&installed));
        assert_eq!(sha256sum(&site.configured), digest);
        let probe = fs::File::open(&site.lock).unwrap();
        assert!(
            matches!(probe.try_lock(), Err(fs::TryLockError::WouldBlock)),
            "the caller's lock outlasts the install"
        );
    }

    const GUIDE_LOCK: &str = "/var/lib/kestrike-directory-lock/kestrike-directory.lock";

    #[test]
    fn the_guide_s_command_for_the_lock_file_run_again_leaves_a_held_lock_file_in_place() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let guide = fs::read_to_string(root.join("docs/agents/reconciler.md")).unwrap();
        let makes = |line: &&str| {
            line.contains(GUIDE_LOCK) && !line.contains("kestrike-reconciler install ")
        };
        let lines: Vec<&str> = guide.lines().filter(makes).collect();
        let [line] = lines.as_slice() else {
            panic!(
                "the guide holds {} lines that name {GUIDE_LOCK} outside the usage of `install`, and the \
                 command that makes the file is one",
                lines.len()
            );
        };
        let scratch = Scratch::new("guide-lock");
        let lock = scratch.path().join("kestrike-directory.lock");
        let made = line.replace(GUIDE_LOCK, "\"$1\"");
        let run = || {
            let mut shell = Command::new("bash");
            shell
                .env("LC_ALL", "C")
                .args(["-c", &made, "bash"])
                .arg(&lock);
            shell.output().unwrap()
        };

        let first = run();
        assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
        let file = fs::metadata(&lock).unwrap();
        assert!(file.is_file() && file.len() == 0, "{file:?}");
        assert_eq!(file.mode() & 0o7777, 0o660);

        let held = fs::OpenOptions::new().append(true).open(&lock).unwrap();
        held.try_lock().unwrap();
        let again = run();
        assert_eq!(again.status.code(), Some(1), "{}", stderr(&again));
        assert!(
            stderr(&again).contains("cannot overwrite existing file"),
            "{}",
            stderr(&again)
        );
        assert_eq!(
            fs::metadata(&lock).unwrap().ino(),
            file.ino(),
            "the second run put another file at the lock's name"
        );
        let next = fs::OpenOptions::new().append(true).open(&lock).unwrap();
        assert!(
            matches!(next.try_lock(), Err(fs::TryLockError::WouldBlock)),
            "the next open of the lock's name took the lock beside the one held"
        );
    }

    #[test]
    fn a_file_size_limit_below_the_former_file_ends_install_at_9_and_by_no_signal() {
        let site = site("install-limit");
        let next = site.scratch.write(NEW, &text(&raised));
        let digest = sha256sum(&next);
        let former = fs::read(&site.configured).unwrap();
        let mut limited = site.command(&next, &digest);
        limit_child(&mut limited);
        let stopped = limited.output().unwrap();
        assert_eq!(stopped.status.signal(), None, "{stopped:?}");
        assert_eq!(stopped.status.code(), Some(9), "{}", stderr(&stopped));
        let line = format!(
            "kestrike-reconciler: candidate {}: the copy of the former file failed: File too large (os error \
             27); {}",
            next.display(),
            site.stood()
        );
        assert_eq!(stderr(&stopped), line);
        assert_eq!(fs::read(&site.configured).unwrap(), former);
        assert_eq!(sha256sum(&next), digest);
        let again = site.install(&next, &digest);
        assert_eq!(again.status.code(), Some(0), "{}", stderr(&again));
        assert_eq!(sha256sum(&site.configured), digest);
    }

    #[test]
    fn each_of_the_twelve_slips_of_an_edit_ends_with_a_sign_of_its_own() {
        let site = site("install-slips");
        let good = text(&raised);
        let refused = |name: &str, candidate: &str, tail: &[&str], sign: &str| {
            let path = site.scratch.write(NEW, candidate);
            let output = site.check(&path, tail);
            assert_eq!(output.status.code(), Some(2), "{name}");
            assert!(output.stdout.is_empty(), "{name}");
            assert!(
                stderr(&output).contains(sign),
                "{name}: {}",
                stderr(&output)
            );
            let digest = sha256sum(&path);
            let mut install = site.command(&path, &digest);
            let output = install.args(tail).output().unwrap();
            assert_eq!(output.status.code(), Some(2), "{name}");
            assert!(
                stderr(&output).contains(sign),
                "{name}: {}",
                stderr(&output)
            );
            assert!(stderr(&output).ends_with(&site.stood()), "{name}");
        };
        refused(
            "the program lacks the version's rise",
            &text(&|directory| directory["zone_hold"] = json!(true)),
            &[],
            ": refused by succession (Version) over directory file ",
        );
        refused(
            "a syntax error in the program, or a program that prints nothing",
            "",
            &[],
            ": failed a check of the directory file: EOF while parsing a value at line 1 column 0",
        );
        refused(
            "a comma where the pipe stands",
            &format!("{good}\n{good}"),
            &[],
            ": failed a check of the directory file: trailing characters at line 2 column 1",
        );
        refused(
            "a field name mistyped",
            &text(&|directory| {
                raised(directory);
                directory["zone_hodl"] = json!(true);
            }),
            &[],
            ": failed a check of the directory file: an unknown field at line 1 column ",
        );
        refused(
            "an update that drops the other hosts",
            &text(&|directory| {
                raised(directory);
                directory["hosts"].as_array_mut().unwrap().remove(0);
            }),
            &[],
            ": failed a check of the directory file: refused: UnlistedKey(Host(11)): a key names host 11, which \
             `hosts` does not list",
        );
        let retiring = text(&|directory| {
            directory["version"] = json!(2);
            directory["hosts"][1]["state"] = json!("retired");
        });
        refused(
            "an index in place of a host number, with no word",
            &retiring,
            &[],
            ": refused by the retirement rule: it sets host 12 to `retired` and no `--retire 12` names that host; ",
        );
        refused(
            "an index in place of a host number, with the word of the host that was meant",
            &retiring,
            &["--retire", "11"],
            ": refused by the retirement rule: it sets host 12 to `retired` and no `--retire 12` names that host; \
             `--retire 11` names a host that it does not set to `retired`; ",
        );

        let shared = site.scratch.write(NEW, &good);
        fs::set_permissions(&shared, std::os::unix::fs::PermissionsExt::from_mode(0o644)).unwrap();
        let private =
            "a key file must belong to this process's user and grant no group or other permission";
        for output in [
            site.check(&shared, &[]),
            site.install(&shared, &sha256sum(&shared)),
        ] {
            assert_eq!(
                output.status.code(),
                Some(2),
                "the candidate made by a redirect"
            );
            assert!(stderr(&output).contains(private), "{}", stderr(&output));
        }

        let alone = |candidate: &str, line: &str| {
            let path = site.scratch.write(NEW, candidate);
            let output = site.check(&path, &[]);
            assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
            assert!(out(&output).contains(line), "{}", out(&output));
        };
        let unlisted = text(&|directory| directory["version"] = json!(2));
        alone(
            &unlisted,
            " admits it: version 1 -> 2; the version alone changed; 2 of at most 4096 hosts listed\n",
        );

        let shell = "exec 9>>\"$1\" && flock --nonblock 9 && echo locked && exec sleep 60";
        let mut holder = Command::new("sh");
        holder.args(["-c", shell, "sh"]).arg(&site.lock);
        let mut holder = ServiceChild(holder.stdout(Stdio::piped()).spawn().unwrap());
        let mut said = [0; 7];
        std::io::Read::read_exact(holder.0.stdout.as_mut().unwrap(), &mut said).unwrap();
        assert_eq!(&said, b"locked\n");
        let path = site.scratch.write(NEW, &good);
        let digest = sha256sum(&path);
        let output = site.install(&path, &digest);
        assert_eq!(
            output.status.code(),
            Some(6),
            "the lock held by another shell"
        );
        assert!(stderr(&output).contains(": another process holds the lock on "));
        drop(holder);

        let draining = text(&|directory| {
            directory["version"] = json!(2);
            directory["hosts"][1]["state"] = json!("draining");
        });
        let second = site.scratch.write("directory.json.new.second", &draining);
        let first = site.install(&path, &digest);
        assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
        let output = site.install(&second, &sha256sum(&second));
        assert_eq!(
            output.status.code(),
            Some(2),
            "each part in a shell of its own"
        );
        assert!(stderr(&output).contains(": refused by succession (Version) over directory file "));

        let twice = site.install(&path, &digest);
        assert_eq!(twice.status.code(), Some(0), "{}", stderr(&twice));
        assert!(
            out(&twice).contains(" admits it: it repeats version 2, "),
            "{}",
            out(&twice)
        );
        let rerun = text(&|directory| {
            raised(directory);
            directory["version"] = json!(3);
        });
        alone(
            &rerun,
            " admits it: version 2 -> 3; the version alone changed; 2 of at most 4096 hosts listed\n",
        );
    }

    /// The first line of `check` identifies the file that serves as the baseline for its reported changes.
    #[test]
    fn check_names_the_file_it_compared_where_install_judges_the_configured_one() {
        let mut site = site("compared-path");
        let other = site.scratch.write("other.json", &text(&|_| {}));
        let next = site.scratch.write(NEW, &text(&raised));
        let line = |compared: &Path, phrases: &str| {
            format!(
                "kestrike-reconciler: candidate {}: zone 1; a loop that last admitted directory file {} admits it: version \
                 1 -> 2; zone_hold false -> true; {phrases}2 of at most 4096 hosts listed\n",
                next.display(),
                compared.display()
            )
        };
        site.config = (site.scratch).config(|config| config["directory"] = json!(other));
        let checked = site.check(&next, &[]);
        assert_eq!(checked.status.code(), Some(0), "{}", stderr(&checked));
        assert!(out(&checked).starts_with(&line(&other, "")), "{checked:?}");
        site.config = site.scratch.config(|_| {});
        site.scratch
            .directory(|directory| directory["hosts"][0]["state"] = json!("draining"));
        let undone = line(&site.configured, "host 11 state draining -> active; ");
        let installed = site.install(&next, &sha256sum(&next));
        assert_eq!(installed.status.code(), Some(0), "{}", stderr(&installed));
        assert!(out(&installed).starts_with(&undone), "{installed:?}");
    }

    /// The compared fixture lists hosts 11 and 12 of zone 1 as `active`.
    #[test]
    fn a_retirement_ends_at_2_by_name_for_a_host_never_drained_and_at_0_behind_a_drain_or_under_the_word_lost()
     {
        let site = site("retire-rows");
        let edited = |version: u64, index: usize, state: &str| {
            let current = fs::read_to_string(&site.configured).unwrap();
            let mut directory: Value = serde_json::from_str(&current).unwrap();
            directory["version"] = json!(version);
            directory["hosts"][index]["state"] = json!(state);
            site.scratch.write(NEW, &directory.to_string())
        };
        let run = |next: &Path, tail: &[&str]| {
            let checked = site.check(next, tail);
            let installed = site.command(next, &sha256sum(next)).args(tail).output();
            (checked, installed.unwrap())
        };
        let named = |next: &Path| format!("kestrike-reconciler: candidate {}: ", next.display());
        let unnamed = |host: u64| {
            format!("it sets host {host} to `retired` and no `--retire {host}` names that host")
        };
        let unretired =
            |host: u64| format!("`--retire {host}` names a host that it does not set to `retired`");
        let undrained = |host: u64| {
            format!(
                "it sets host {host} to `retired`, which the compared directory does not list `draining`, and no \
                 `--lost {host}` names that host"
            )
        };
        let refused = |index: usize, tail: &[&str], parts: &[String]| {
            let former = fs::read(&site.configured).unwrap();
            let next = edited(2, index, "retired");
            let (checked, installed) = run(&next, tail);
            let rule = format!(
                "{}refused by the retirement rule: {}; every later directory keeps a retired host retired",
                named(&next),
                parts.join("; ")
            );
            assert_eq!(checked.status.code(), Some(2), "{tail:?}");
            assert_eq!(stderr(&checked), format!("{rule}\n"), "{tail:?}");
            assert_eq!(installed.status.code(), Some(2), "{tail:?}");
            assert_eq!(stderr(&installed), format!("{rule}; {}", site.stood()));
            assert!(checked.stdout.is_empty() && installed.stdout.is_empty());
            assert_eq!(fs::read(&site.configured).unwrap(), former, "{tail:?}");
        };
        refused(0, &["--retire", "11"], &[undrained(11)]);
        refused(
            1,
            &["--retire", "11"],
            &[unnamed(12), unretired(11), undrained(12)],
        );
        refused(
            0,
            &["--retire", "12"],
            &[unnamed(11), unretired(12), undrained(11)],
        );
        refused(1, &["--retire", "12"], &[undrained(12)]);
        let admitted = |next: &Path, tail: &[&str], phrases: &str| {
            let (checked, installed) = run(next, tail);
            let line = format!(
                "{}zone 1; a loop that last admitted directory file {} admits it: {phrases}; 2 of at most 4096 \
                 hosts listed\n",
                named(next),
                site.configured.display()
            );
            assert_eq!(checked.status.code(), Some(0), "{}", stderr(&checked));
            assert!(out(&checked).starts_with(&line), "{}", out(&checked));
            assert_eq!(installed.status.code(), Some(0), "{}", stderr(&installed));
            assert!(out(&installed).starts_with(&line), "{}", out(&installed));
        };
        let drain = edited(2, 0, "draining");
        admitted(
            &drain,
            &[],
            "version 1 -> 2; host 11 state active -> draining",
        );
        let neighbour = edited(3, 1, "retired");
        let (checked, _) = run(&neighbour, &["--retire", "12"]);
        assert_eq!(checked.status.code(), Some(2));
        assert!(
            stderr(&checked).contains(&undrained(12)),
            "{}",
            stderr(&checked)
        );
        let retire = edited(3, 0, "retired");
        let tail = ["--retire", "11"];
        admitted(
            &retire,
            &tail,
            "version 2 -> 3; host 11 state draining -> retired",
        );
        let lost = edited(4, 1, "retired");
        let tail = ["--retire", "12", "--lost", "12"];
        let phrases = "version 3 -> 4; host 12 state active -> retired; host 12 is retired with no drain under \
                       `--lost 12`, the word for a host whose instance i-0000000000000000c reads terminated; this \
                       command reads no instance";
        admitted(&lost, &tail, phrases);
    }

    #[test]
    fn check_and_install_open_their_first_line_with_the_zone_of_the_directory_they_judge() {
        let mut site = site("zone-line");
        site.config = site.scratch.config(|config| config["zone"] = json!(2));
        let neighbour = |directory: &mut Value| {
            directory["zone"] = json!(2);
            for (host, instance, digits) in [
                (21, "i-0000000000000000d", ["5", "7"]),
                (22, "i-0000000000000000e", ["6", "8"]),
            ] {
                directory["hosts"].as_array_mut().unwrap().push(json!({
                    "host": host, "instance": instance, "zone": 2, "partition": 1, "color": 0, "state": "active"
                }));
                for (list, digit) in ["report_keys", "request_keys"].into_iter().zip(digits) {
                    let key = json!({ "host": host, "key": digit.repeat(64) });
                    directory[list].as_array_mut().unwrap().push(key);
                }
            }
        };
        site.scratch.directory(neighbour);
        let next = site.scratch.write(
            NEW,
            &text(&|directory| {
                neighbour(directory);
                directory["version"] = json!(2);
                directory["hosts"][0]["state"] = json!("draining");
            }),
        );
        let line = format!(
            "kestrike-reconciler: candidate {}: zone 2; a loop that last admitted directory file {} admits it: \
             version 1 -> 2; host 11 state active -> draining; 4 of at most 4096 hosts listed\n",
            next.display(),
            site.configured.display()
        );
        let checked = site.check(&next, &[]);
        assert_eq!(checked.status.code(), Some(0), "{}", stderr(&checked));
        assert!(out(&checked).starts_with(&line), "{}", out(&checked));
        let installed = site.install(&next, &sha256sum(&next));
        assert_eq!(installed.status.code(), Some(0), "{}", stderr(&installed));
        assert!(out(&installed).starts_with(&line), "{}", out(&installed));
        let again = site.check(&next, &[]);
        assert!(
            out(&again).contains(": zone 2; a loop that last admitted directory file "),
            "{}",
            out(&again)
        );
        fs::remove_file(&site.configured).unwrap();
        let first = site.check(&next, &[]);
        assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
        let opens = format!(
            "kestrike-reconciler: candidate {}: zone 2; no directory file stands at ",
            next.display()
        );
        assert!(out(&first).starts_with(&opens), "{}", out(&first));
    }

    #[test]
    fn check_prints_a_line_of_its_own_for_a_host_of_another_zone_that_an_edit_adds_or_sets_active()
    {
        let added = |zone: u64, state: &'static str, version: u64| {
            text(&move |directory| {
                directory["version"] = json!(version);
                directory["hosts"].as_array_mut().unwrap().push(json!({
                    "host": 13, "instance": "i-0000000000000000d", "zone": zone, "partition": 3, "color": 0,
                    "state": state
                }));
                for (list, digit) in [("report_keys", "3"), ("request_keys", "4")] {
                    let key = json!({ "host": 13, "key": digit.repeat(64) });
                    directory[list].as_array_mut().unwrap().push(key);
                }
            })
        };
        let lines = |site: &Site, next: &Path| {
            let checked = site.check(next, &[]);
            assert_eq!(checked.status.code(), Some(0), "{}", stderr(&checked));
            assert!(checked.stderr.is_empty(), "{}", stderr(&checked));
            let named = format!("kestrike-reconciler: candidate {}: ", next.display());
            let printed = out(&checked);
            let lines: Vec<String> = printed
                .lines()
                .map(|line| line.strip_prefix(&named).expect(line).to_owned())
                .collect();
            assert!(
                lines[0].starts_with("zone 1; a loop that last admitted "),
                "{printed}"
            );
            let digest = format!("SHA-256 of its bytes {}", sha256sum(next));
            assert_eq!(lines.last(), Some(&digest), "{printed}");
            lines[1..lines.len() - 1].to_vec()
        };
        let site = site("zone-of-a-host");
        let other = site.scratch.write(NEW, &added(2, "draining", 2));
        let listed = "host 13 is added with zone 2, another zone than the directory file's zone 1";
        assert_eq!(lines(&site, &other), [listed]);
        let installed = site.install(&other, &sha256sum(&other));
        assert_eq!(installed.status.code(), Some(0), "{}", stderr(&installed));
        assert_eq!(out(&installed).lines().count(), 2, "{}", out(&installed));
        let active = site.scratch.write(NEW, &added(2, "active", 3));
        let set =
            "host 13 is set to `active` with zone 2, another zone than the directory file's zone 1";
        assert_eq!(lines(&site, &active), [set]);
        let held = site.scratch.write(
            NEW,
            &text(&|directory| {
                let mut next: Value = serde_json::from_str(&added(2, "draining", 3)).unwrap();
                next["zone_hold"] = json!(true);
                *directory = next;
            }),
        );
        assert_eq!(lines(&site, &held), [""; 0]);
        let inside = self::site("zone-of-its-own-host");
        let own = inside.scratch.write(NEW, &added(1, "draining", 2));
        assert_eq!(lines(&inside, &own), [""; 0]);
    }

    #[test]
    fn the_loop_admits_what_install_put_in_place_under_the_phrases_check_and_install_printed() {
        let scratch = Scratch::new("install-loop");
        let mut child = spawn(&scratch, "directory");
        await_line(&scratch, 0, |_| true);
        let site = Site {
            config: scratch.path().join("config.json"),
            configured: scratch.path().join("directory.json"),
            lock: scratch.write("lock", ""),
            scratch,
        };
        let edited = text(&|directory| {
            raised(directory);
            directory["report_keys"][0]["key"] = json!("7e".repeat(32));
            directory["shards"][1]["layout"]["units"] = json!(128);
        });
        let next = site.scratch.write(NEW, &edited);
        let digest = sha256sum(&next);
        let phrases = "version 1 -> 2; zone_hold false -> true; host 11 report key replaced, SHA-256 of its 32 \
                       bytes 3af805c48a2c0ebeed554ca823ab935ac1be570533b651122cf517791fa1561c; shard 2 layout \
                       changed, units 64 -> 128; 2 of at most 4096 hosts listed";
        let line = format!(
            "kestrike-reconciler: candidate {}: zone 1; a loop that last admitted directory file {} admits it: {phrases}\n",
            next.display(),
            site.configured.display()
        );
        let checked = site.check(&next, &[]);
        assert!(out(&checked).starts_with(&line), "{}", out(&checked));
        let installed = site.install(&next, &digest);
        assert_eq!(installed.status.code(), Some(0), "{}", stderr(&installed));
        assert!(out(&installed).starts_with(&line), "{}", out(&installed));
        let admitted = format!(
            "directory file {}: admitted: {phrases}\n",
            site.configured.display()
        );
        let log = || fs::read_to_string(site.scratch.path().join("stderr")).unwrap();
        let until = Instant::now() + Duration::from_secs(60);
        while !log().contains(&admitted) {
            assert!(Instant::now() < until && child.running(), "{}", log());
            std::thread::sleep(Duration::from_millis(10));
        }
        child.signal(libc::SIGTERM);
        assert_eq!(exit_code(&mut child), Some(0));
        assert_eq!(log().matches(": admitted: ").count(), 1, "{}", log());
    }

    fn in_time(run: impl Fn() -> Output) -> Output {
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            let output = run();
            if !stderr(&output).contains(" is late: ") || Instant::now() > until {
                return output;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_repair_goes_in_under_the_copy_of_the_file_the_running_loop_holds_and_under_no_older_copy()
    {
        let scratch = Scratch::new("install-held");
        let mut child = spawn(&scratch, "directory");
        await_line(&scratch, 0, |_| true);
        let site = Site {
            config: scratch.path().join("config.json"),
            configured: scratch.path().join("directory.json"),
            lock: scratch.write("lock", ""),
            scratch,
        };
        let log = || fs::read_to_string(site.scratch.path().join("stderr")).unwrap();
        let await_log = |line: &str, child: &mut ServiceChild| {
            let until = Instant::now() + Duration::from_secs(60);
            while !log().contains(line) {
                assert!(Instant::now() < until && child.running(), "{}", log());
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let older = PathBuf::from(site.kept(0));
        let second = site.scratch.write(NEW, &text(&raised));
        let held_digest = sha256sum(&second);
        let installed = site.install(&second, &held_digest);
        assert_eq!(installed.status.code(), Some(0), "{}", stderr(&installed));
        await_log(": admitted: version 1 -> 2; ", &mut child);
        let outside = text(&|directory| {
            directory["version"] = json!(3);
            directory["hosts"][0]["instance"] = json!("i-0000000000000000f");
        });
        site.scratch.write("directory.json", &outside);
        let refused_digest = sha256sum(&site.configured);
        let printed = status_lines(&site.scratch).len();
        let refused = await_line(&site.scratch, printed + 1, |line| {
            line.contains("states=Unobserved:2")
        });
        let document = document_at(&site.scratch, refused);
        assert_eq!(
            document["directory_read"],
            json!({ "outcome": "refused", "succession": "Reassigned(Host(11))", "sha256": refused_digest }),
            "{document}"
        );
        assert_eq!(
            document["directory_held"],
            json!({ "version": 2, "sha256": held_digest }),
            "{document}"
        );
        let repair = text(&|directory| {
            raised(directory);
            directory["version"] = json!(4);
        });
        let repair = site.scratch.write("directory.json.repair", &repair);
        let older_digest = sha256sum(&older);
        let under = |copy: &Path, digest: &str| {
            let copy = copy.to_str().unwrap().to_owned();
            let tail = ["--prior", &copy, "--prior-sha256", digest];
            in_time(|| site.check(&repair, &tail))
        };
        let wrong = under(&older, &older_digest);
        assert_eq!(wrong.status.code(), Some(2), "{wrong:?}");
        let names = format!(
            "reads `refused` and its loop holds version 2, SHA-256 {held_digest}; the bytes of {} have SHA-256 \
             {older_digest}\n",
            older.display()
        );
        assert!(stderr(&wrong).ends_with(&names), "{}", stderr(&wrong));
        let right = under(&second, &held_digest);
        assert_eq!(right.status.code(), Some(0), "{}", stderr(&right));
        let line = format!(
            "kestrike-reconciler: candidate {}: zone 1; a loop that last admitted directory file {} admits it: \
             version 2 -> 4; the version alone changed; 2 of at most 4096 hosts listed\n",
            repair.display(),
            second.display()
        );
        assert!(out(&right).starts_with(&line), "{}", out(&right));
        let digest = sha256sum(&repair);
        let installed = in_time(|| {
            let mut command = site.command(&repair, &digest);
            command.args(["--prior".as_ref(), second.as_os_str()]);
            command.args(["--prior-sha256", &held_digest]);
            command.output().unwrap()
        });
        assert_eq!(installed.status.code(), Some(0), "{}", stderr(&installed));
        assert!(out(&installed).starts_with(&line), "{}", out(&installed));
        await_log(
            ": admitted: version 2 -> 4; 2 of at most 4096 hosts listed\n",
            &mut child,
        );
        child.signal(libc::SIGTERM);
        assert_eq!(exit_code(&mut child), Some(0));
    }

    #[test]
    fn a_shard_added_under_the_default_cap_is_named_with_the_cap_that_stays() {
        let scratch = Scratch::new("install-cap");
        let mut child = spawn(&scratch, "directory");
        await_line(&scratch, 0, |_| true);
        let site = Site {
            config: scratch.path().join("config.json"),
            configured: scratch.path().join("directory.json"),
            lock: scratch.write("lock", ""),
            scratch,
        };
        let edited = text(&|directory| {
            directory["version"] = json!(2);
            let mut added = directory["shards"][1].clone();
            added["shard"] = json!(3);
            directory["shards"].as_array_mut().unwrap().push(added);
        });
        let next = site.scratch.write(NEW, &edited);
        let digest = sha256sum(&next);
        let installed = site.install(&next, &digest);
        assert_eq!(installed.status.code(), Some(0), "{}", stderr(&installed));
        let admitted = format!(
            "directory file {}: admitted: version 1 -> 2; shard 3 added, units 64, slots 3, slot_units 3, entries \
             64; 2 of at most 4096 hosts listed\n",
            site.configured.display()
        );
        let log = || fs::read_to_string(site.scratch.path().join("stderr")).unwrap();
        let until = Instant::now() + Duration::from_secs(60);
        while !log().contains(&admitted) {
            assert!(Instant::now() < until && child.running(), "{}", log());
            std::thread::sleep(Duration::from_millis(10));
        }
        let printed = status_lines(&site.scratch).len();
        await_line(&site.scratch, printed + 2, |_| true);
        child.signal(libc::SIGTERM);
        assert_eq!(exit_code(&mut child), Some(0));
        let named = "the directory lists 3 shards and the census cap stays 2";
        assert_eq!(log().matches(named).count(), 1, "{}", log());
    }
}

/// `run` through the binary, and over the fakes in the child process.
mod runs {
    use super::*;

    /// The binary checks the state directory before it opens the store table, so these runs send no request.
    #[test]
    fn run_on_an_uninitialized_state_directory_exits_4() {
        let scratch = Scratch::new("uninitialized");
        let config = scratch.config(|_| {});
        let missing = command("run", &config);
        assert_eq!(missing.status.code(), Some(4), "{}", stderr(&missing));
        fs::create_dir(scratch.path().join("state")).unwrap();
        fs::set_permissions(
            scratch.path().join("state"),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .unwrap();
        let empty = command("run", &config);
        assert_eq!(empty.status.code(), Some(4), "{}", stderr(&empty));
        assert!(!stderr(&empty).contains("times in force"), "{empty:?}");
        assert!(
            stderr(&empty).contains("no watermark is recorded"),
            "{}",
            stderr(&empty)
        );
        assert!(
            stderr(&empty).contains("run `init` only for the first reconciler the zone has had")
                && stderr(&empty).contains("on this host or another")
                && !stderr(&empty).contains("for a new state directory"),
            "the line sends a host that takes a zone over to `init`: {}",
            stderr(&empty)
        );
        // The exit-4 line names the state directory by its configured path, as `init`'s does, and a watermark
        // that does not decode by its file and the condition.
        let state = scratch.path().join("state");
        let named = format!("kestrike-reconciler: state directory {}: ", state.display());
        assert!(stderr(&empty).starts_with(&named), "{}", stderr(&empty));
        assert!(stderr(&missing).starts_with(&named), "{}", stderr(&missing));
        fs::write(state.join("status.json"), "{}").unwrap();
        let used = command("run", &config);
        assert_eq!(used.status.code(), Some(4), "{}", stderr(&used));
        let cause = "the directory holds no watermark and holds another entry, and `init` records the empty \
                     watermark only in an empty directory; ";
        assert!(
            stderr(&used).starts_with(&format!("{named}{cause}")),
            "{}",
            stderr(&used)
        );
        let refused = command("init", &config);
        assert_eq!(refused.status.code(), Some(4), "{}", stderr(&refused));
        assert_eq!(stderr(&refused), stderr(&used));
        fs::remove_file(state.join("status.json")).unwrap();
        let init = command("init", &config);
        assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
        fs::write(state.join("watermark"), b"no watermark\n").unwrap();
        let undecoded = command("run", &config);
        assert_eq!(undecoded.status.code(), Some(4));
        assert_eq!(
            stderr(&undecoded),
            format!("{named}the file `watermark` does not decode as a watermark\n")
        );
        fs::remove_file(state.join("watermark")).unwrap();
        std::os::unix::fs::symlink(scratch.path().join("elsewhere"), state.join("watermark"))
            .unwrap();
        let linked = command("run", &config);
        assert_eq!(linked.status.code(), Some(4));
        let refused = std::io::Error::from_raw_os_error(libc::ELOOP);
        assert_eq!(
            stderr(&linked),
            format!("{named}the file `watermark`: {refused}\n")
        );
    }

    /// `sha256sum` prints these digests for the first 32 bytes of a 64-slot watermark header under versions 1
    /// and 4: `WMRK`, the version and the slot count as big-endian integers, and 22 zero bytes.
    pub(super) const UNREAD_HEADERS: [(u16, &str); 2] = [
        (
            1,
            "59590de13b9084dffd05e2007199afc610e78db9128e79f306f083154bd07f11",
        ),
        (
            4,
            "23e922103897cf5e4d46eebadbbbb7305370013ddb553a9828dc9d6c4c8c15d6",
        ),
    ];

    #[test]
    fn run_over_a_watermark_of_an_unread_version_exits_4_naming_the_version_and_its_writer() {
        let mut rows: Vec<(String, Vec<u8>, String, String)> = UNREAD_HEADERS
            .iter()
            .map(|(version, digest)| {
                let file = under_header(*version, digest);
                let cause =
                    format!("format version {version}, this build reads versions 2 and 3");
                let line = format!(
                    "the file `watermark`: {cause}; run the binary that wrote it; the file stands as it was \
                     written\n"
                );
                (format!("version {version}"), file, line, cause)
            })
            .collect();
        let mut torn = MARKED.to_vec();
        torn[70] ^= 1;
        let damaged = "the file `watermark` does not decode as a watermark\n".to_owned();
        let case = "a changed byte in a slot".to_owned();
        rows.push((case, torn, damaged, "invalid data".to_owned()));
        for (case, file, line, cause) in rows {
            let scratch = Scratch::new("unread-watermark");
            let config = scratch.config(|_| {});
            let init = command("init", &config);
            assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
            let state = scratch.path().join("state");
            let watermark = state.join("watermark");
            fs::write(&watermark, &file).unwrap();
            let run = command("run", &config);
            let stands = fs::read(&watermark).unwrap() == file;
            let line = format!(
                "kestrike-reconciler: state directory {}: {line}",
                state.display()
            );
            assert_eq!(
                (run.status.code(), stderr(&run), stands),
                (Some(4), line, true),
                "(the exit, standard error, the watermark holds its bytes): {case}"
            );
            stage_marked(&state);
            let staged = command("run", &config);
            let said = stderr(&staged);
            let beside = format!("the log \"watermark\" beside it does not load: {cause}; ");
            let unread = cause.starts_with("format version");
            let step = match unread {
                true => format!("the file `watermark` states {cause}; {WRITER_FIRST}"),
                false => KEPT_STEP.to_owned(),
            };
            let stand = (
                fs::read(&watermark).unwrap() == file,
                fs::read(state.join("watermark.tmp")).unwrap() == MARKED,
            );
            assert_eq!(
                (
                    staged.status.code(),
                    said.contains(&beside),
                    said.ends_with(&format!("{cause}; {step}\n")),
                    stand
                ),
                (Some(4), true, true, (true, true)),
                "(the exit, the kept line names the cause, the line ends in the whole step of that cause, \
                 both files hold their bytes): {case}: {said}"
            );
        }
    }

    /// The child process: runs the scenario [`SCENARIO`] names over the scratch directory [`CHILD`] names and
    /// exits with the run's code. It runs only where a case started it ([`child_of`]); in any other run of the
    /// suite it returns at once.
    #[test]
    fn child() {
        let Some(scratch) = child_of("runs::child") else {
            return;
        };
        let scenario = std::env::var(SCENARIO).unwrap();
        let service = config::load(&scratch.join("config.json")).unwrap();
        let log = Log::default();
        let mut table = FakeTable {
            log: log.clone(),
            items: BTreeMap::new(),
            once: Vec::new(),
            link: None,
            limit: scenario == "refused",
            rises: scenario.starts_with("roomless"),
            faults: Vec::new(),
            lost: None,
        };
        let lost = Rc::new(Cell::new(None));
        let record = Item {
            version: Version::FIRST,
            value: shard_record().encode(),
        };
        table.items.insert("shard#1".to_owned(), record);
        let state = scratch.join("state");
        let mut block = None;
        let pause = match scenario.as_str() {
            "steady" => Some(PAUSED_TICK),
            "faulted-shards" => {
                table.faults.push(("shard#", Fault::Unsent));
                table.lost = Some((FAULTED_TICK, Rc::clone(&lost)));
                Some(PAUSED_TICK)
            }
            "regression" => {
                table.once.push("shard#1".to_owned());
                None
            }
            "unpublished" => {
                block = Some(2);
                None
            }
            "withdrawn-unpublished" => {
                table.once.push("shard#1".to_owned());
                block = Some(2);
                None
            }
            "withdrawn-clock" => {
                table.once.push("shard#1".to_owned());
                None
            }
            "directory" | "stamped" | "clock" | "late" => None,
            "absent" => {
                table.items.clear();
                Some(2)
            }
            "malformed" => {
                fs::write(state.join("watermark"), b"not a watermark").unwrap();
                None
            }
            "staged" => {
                fs::write(state.join("watermark.tmp"), b"a cut watermark").unwrap();
                None
            }
            "limited" => {
                stage_marked(&state);
                // SAFETY: `SIGXFSZ` accepts `SIG_DFL` as a disposition.
                let set = unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_DFL) };
                assert_ne!(set, libc::SIG_ERR);
                file_size_limit(Some(LIMIT));
                None
            }
            "linked" => {
                fs::hard_link(state.join("watermark"), scratch.join("second-name")).unwrap();
                None
            }
            "linked-malformed" => {
                fs::write(state.join("watermark"), b"not a watermark").unwrap();
                fs::hard_link(state.join("watermark"), scratch.join("second-name")).unwrap();
                None
            }
            "linked-late" => {
                table.link = Some((state.join("watermark"), scratch.join("second-name")));
                None
            }
            "denied" => {
                let code = "com.amazonaws.dynamodb.v20120810#AccessDeniedException";
                table.faults.push(("", Fault::Error(code.to_owned())));
                None
            }
            "unsent-shards" => {
                table.faults.push(("shard#", Fault::Unsent));
                None
            }
            "mixed-shards" => {
                table.faults.push(("shard#1", Fault::Unsent));
                table.faults.push(("shard#", Fault::Transport));
                None
            }
            "transport" => {
                table.faults.push(("", Fault::Transport));
                None
            }
            "escaped" => {
                let code = "com.amazonaws.dynamodb.v20120810#Throttled\nBy\u{1b}[2K";
                table.faults.push(("", Fault::Error(code.to_owned())));
                None
            }
            "clash-shards" => {
                let code = "com.amazonaws.dynamodb.v20120810#Transport";
                table
                    .faults
                    .push(("shard#1", Fault::Error(code.to_owned())));
                table.faults.push(("shard#", Fault::Transport));
                None
            }
            "unlisted-denied" => {
                let code = "com.amazonaws.dynamodb.v20120810#AccessDeniedException";
                table.faults.push(("", Fault::Error(code.to_owned())));
                None
            }
            "unopened" | "stopped" | "unlisted" | "uncaused" | "refused" => None,
            "roomless" | "roomless-raise" => None,
            "relisted" | "relisted-unpublished" | "relisted-clock" => None,
            other => panic!("unknown scenario {other}"),
        };
        let volumes = FakeVolumes {
            log: log.clone(),
            scratch: scratch.clone(),
            pause,
            block,
            relist: scenario.starts_with("relisted"),
            unlisted: scenario.starts_with("unlisted") || scenario == "uncaused",
            uncaused: scenario == "uncaused",
        };
        let instances = FakeInstances(log.clone(), scenario.starts_with("unlisted"));
        let refused = scenario == "refused";
        // In the `roomless` scenarios the file system takes no byte of a tick's files until the third tick's
        // start: from behind the second tick's reads under `roomless`, and from behind its census read, ahead of
        // the watermark's raise, under `roomless-raise`. The third tick is the run's last.
        let roomless = scenario.starts_with("roomless");
        let mut read_ticks = 0;
        // Under `roomless` each clock reading behind the one that ends the second tick stands two tick periods
        // later, so that tick's publish takes longer than a tick period.
        let tried = Rc::new(Cell::new(0_u64));
        let ended = Rc::clone(&tried);
        let faults = move || {
            read_ticks += 1;
            if roomless && read_ticks == 2 {
                file_size_limit(Some(0));
                ended.set(1);
            }
            if roomless && read_ticks == 3 {
                // SAFETY: `serve` installed the stop handler ahead of its first tick, and the handler sets a flag.
                assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
            }
            if refused {
                file_size_limit(None);
            }
            lost.take()
        };
        let opener = || {
            log.borrow_mut().push("DescribeTable".to_owned());
            match scenario.as_str() {
                "unopened" | "linked" | "linked-malformed" => {
                    Err("DescribeTable refused".to_owned())
                }
                "stopped" => {
                    // SAFETY: The `stopped` scenario requires `serve` to install the stop handler before the opener
                    // raises SIGTERM.
                    assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
                    assert!(signal::stopping());
                    Ok((table, faults))
                }
                _ => Ok((table, faults)),
            }
        };
        // The `clock` and `withdrawn-clock` scenarios fail each clock read after the second read of shard 1's
        // record, so the first failed read ends the second tick. `relisted-clock` counts the wall clock's stamps,
        // one per tick, because a succession refusal skips the store read. The `directory` scenario saves a copy of
        // each published document at each clock read. The `late` scenario moves the clock one hour on inside the second
        // tick, so the third starts past the gap.
        let stamps = std::cell::Cell::new(0);
        let clock = || {
            if matches!(scenario.as_str(), "directory" | "stamped") {
                keep_by_tick(&scratch);
            }
            let reads = (log.borrow().iter())
                .filter(|call| *call == "GetItem shard#1")
                .count();
            let censuses = (log.borrow().iter())
                .filter(|call| *call == "GetItem standbys#1")
                .count();
            if scenario == "roomless-raise" && censuses == 2 {
                file_size_limit(Some(0));
            }
            let ticks = if scenario == "relisted-clock" {
                stamps.get()
            } else {
                reads
            };
            if scenario.ends_with("clock") && ticks >= 2 {
                return Err(std::io::Error::other("no clock reading"));
            }
            let late_us = u64::from(scenario == "late" && stamps.get() >= 2) * 3_600_000_000;
            if tried.get() > 0 {
                tried.set(tried.get() + 1);
            }
            let late_us = late_us + u64::from(tried.get() > 2) * 100_000;
            signal::boot_us().map(|now_us| now_us + late_us)
        };
        let ahead_us: u64 = std::env::var(AHEAD).map_or(0, |ahead| ahead.parse().unwrap());
        let ahead_reads =
            std::env::var(AHEAD_READS).map_or(usize::MAX, |reads| reads.parse().unwrap());
        let wall = || {
            stamps.set(stamps.get() + 1);
            if roomless && stamps.get() == 3 {
                file_size_limit(None);
                let behind = scratch.join("behind-2");
                fs::create_dir(&behind).unwrap();
                for entry in fs::read_dir(&state).unwrap() {
                    let entry = entry.unwrap();
                    fs::copy(entry.path(), behind.join(entry.file_name())).unwrap();
                }
            }
            let stamp = run::wall_us()
                + if stamps.get() <= ahead_reads {
                    ahead_us
                } else {
                    0
                };
            if scenario == "stamped" && stamps.get() == 2 {
                replace_directory(&scratch, 2);
                fs::write(scratch.join("stamp"), stamp.to_string()).unwrap();
            }
            if scenario == "relisted-unpublished" && stamps.get() == 2 {
                fs::remove_file(state.join("status.json")).unwrap();
                fs::create_dir(state.join("status.json")).unwrap();
            }
            stamp
        };
        let exit = run::serve(&service, opener, instances, volumes, clock, wall);
        if scenario == "limited" || roomless {
            file_size_limit(None);
        }
        let record = json!({ "exit": format!("{exit:?}"), "calls": *log.borrow() });
        fs::write(scratch.join("calls.json"), record.to_string()).unwrap();
        std::process::exit(i32::from(exit.code()));
    }

    /// READ-FAULT: each tick names each source whose reads failed in it on one line of standard error, and no other
    /// source. Under a store that refuses every read with a code the line holds the census key, the first read of
    /// a tick, and the code behind its namespace; under one whose shard reads end before a request byte it holds
    /// the first shard's key, the fault and the count of both shards' sends; and under zone listings that fail it
    /// holds what each listing names. The expected keys and counts are the reads of a zone of two shards: one
    /// census read, then one record read per shard. When the first send returns `ReadFailure::Lost`, the client
    /// retries the census or record read once while the tick's `Resends` permits. A tick whose shard reads
    /// fail leaves both shards unread, so the next tick starts at the other shard (READ-ROTATION), and the first
    /// failed shard read alternates between the two shards.
    ///
    /// The last document's rows that read `Unavailable` name the fault where every failed store read of the tick
    /// returned one, and read `Unavailable` alone where the two shards' reads returned two faults; failed
    /// listings leave no such row.
    #[test]
    fn a_tick_names_each_source_whose_reads_failed_on_one_line_with_its_first_failure() {
        let instances = format!("instances: {}", UNLISTED[0]);
        let volumes = format!("volumes: {}", UNLISTED[1]);
        let both = |faults: [&str; 2], sends: u8| {
            [1, 2].map(|shard| {
                let fault = faults[shard - 1];
                let (later, differs) = (3 - shard, faults[2 - shard]);
                let other = match differs == fault {
                    true => String::new(),
                    false => format!(
                        "; the first with another fault: GetItem of shard#{later} returned {differs}"
                    ),
                };
                format!(
                    "store: GetItem of shard#{shard} returned {fault}; {sends} reads of this source failed in the tick{other}"
                )
            })
        };
        let denied = "store: GetItem of standbys#1 returned AccessDeniedException".to_owned();
        /// A scenario, its lines of an odd tick and of an even one, and the errors of its `Unavailable` rows.
        type Case = (&'static str, [Vec<String>; 2], &'static [&'static str]);
        let census = |fault: &str| format!("store: GetItem of standbys#1 returned {fault}");
        let lost = format!(
            "{}; 2 reads of this source failed in the tick",
            census("Transport")
        );
        let uncaused = "volumes: the listing failed and names no cause".to_owned();
        let cases: [Case; 9] = [
            (
                "denied",
                [vec![denied.clone()], vec![denied.clone()]],
                &["Unavailable(AccessDeniedException)"],
            ),
            (
                "transport",
                [0, 1].map(|_| vec![lost.clone()]),
                &["Unavailable(Transport)"],
            ),
            (
                "escaped",
                [0, 1].map(|_| vec![census(r"Throttled\nBy\u{1b}[2K")]),
                &[r"Unavailable(Throttled\nBy\u{1b}[2K)"],
            ),
            (
                "clash-shards",
                both(["#Transport", "Transport"], 3).map(|line| vec![line]),
                &["Unavailable"],
            ),
            ("uncaused", [0, 1].map(|_| vec![uncaused.clone()]), &[]),
            (
                "unlisted-denied",
                [0, 1].map(|_| vec![instances.clone(), volumes.clone(), denied.clone()]),
                &["Unavailable(AccessDeniedException)"],
            ),
            (
                "unsent-shards",
                both(["Unsent", "Unsent"], 4).map(|line| vec![line]),
                &["Unavailable(Unsent)"],
            ),
            (
                "mixed-shards",
                both(["Unsent", "Transport"], 4).map(|line| vec![line]),
                &["Unavailable"],
            ),
            (
                "unlisted",
                [0, 1].map(|_| vec![instances.clone(), volumes.clone()]),
                &[],
            ),
        ];
        for (scenario, named, errors) in cases {
            let scratch = Scratch::new(scenario);
            let mut child = spawn(&scratch, scenario);
            await_line(&scratch, 1, |_| true);
            child.signal(libc::SIGTERM);
            assert_eq!(exit_code(&mut child), Some(0));
            let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
            let ticks = status_lines(&scratch).len();
            assert!(ticks >= 2, "{scenario}: {ticks} ticks");
            let expected: Vec<String> = (1..=ticks)
                .flat_map(|tick| {
                    (named[(tick - 1) % 2].iter())
                        .map(move |line| format!("kestrike-reconciler: tick {tick}: {line}"))
                })
                .collect();
            let numbered = |rest: &str| {
                (rest.split_once(": "))
                    .is_some_and(|(tick, _)| tick.bytes().all(|b| b.is_ascii_digit()))
            };
            let printed: Vec<&str> = (log.lines())
                .filter(|line| {
                    (line.strip_prefix("kestrike-reconciler: tick ")).is_some_and(numbered)
                })
                .collect();
            assert_eq!(printed, expected, "{scenario}");
            let document = read_json(&scratch.path().join("state").join("status.json"));
            let admitted = json!({ "outcome": "admitted", "version": 1 });
            assert_eq!(
                (&document["directory_read"], &document["directory_version"]),
                (&admitted, &json!(1)),
                "{scenario}: {document}"
            );
            let mut unavailable: Vec<&str> = (document["shards"].as_array().unwrap().iter())
                .filter_map(|row| row["error"].as_str())
                .filter(|error| error.starts_with("Unavailable"))
                .collect();
            unavailable.dedup();
            assert_eq!(unavailable, errors, "{scenario}: {document}");
            let complete = ["instances", "volumes"].map(|listing| {
                let failed = format!("{listing}: ");
                let named = named[0].iter().any(|line| line.starts_with(&failed));
                (listing, &document["complete"][listing], json!(!named))
            });
            for (listing, read, expected) in complete {
                assert_eq!(read, &expected, "{scenario}: {listing}: {document}");
            }
        }
    }

    #[test]
    fn a_tick_publishes_its_status_ahead_of_failure_lines_that_wait_on_standard_error() {
        use std::io::{Read as _, Write as _};
        use std::os::fd::AsRawFd;
        let scratch = Scratch::new("stderr-full");
        let init = command("init", &configure(&scratch));
        assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
        let times = (init.stdout.split_inclusive(|&byte| byte == b'\n')).next_back();
        let times = times.unwrap();
        assert!(times.starts_with(
            b"kestrike-reconciler: zone=1 name=zz-fixture-1a writer=900; times in force"
        ));
        let (mut held, mut full) = std::io::pipe().unwrap();
        let descriptor = full.as_raw_fd();
        let flags = |flags: libc::c_int| {
            // SAFETY: `descriptor` is this case's own open pipe end.
            assert_eq!(unsafe { libc::fcntl(descriptor, libc::F_SETFL, flags) }, 0);
        };
        flags(libc::O_NONBLOCK);
        for chunk in [4096, 1] {
            while full.write(&vec![0; chunk]).is_ok() {}
        }
        // One page read from the head of the full pipe frees one buffer. The filler leaves exactly `room` bytes
        // free in that buffer, the two lines a run prints ahead of its first tick.
        let room = times.len() + opened(&scratch).len() + 1;
        // SAFETY: `_SC_PAGESIZE` is a valid `sysconf` selector.
        let page = usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap();
        assert!(room < page, "{room} bytes");
        held.read_exact(&mut vec![0; page]).unwrap();
        full.write_all(&vec![0; page - room]).unwrap();
        assert!(full.write(&vec![0; room + 1]).is_err());
        flags(0);
        let mut child = start_with(&scratch, "unlisted", Stdio::from(full));
        let state = scratch.path().join("state");
        let until = Instant::now() + Duration::from_secs(10);
        while !(state.join("status.json").exists() && state.join("status.sealed").exists()) {
            assert!(
                Instant::now() < until && child.running(),
                "the first tick published nothing while its lines waited on standard error"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(read_json(&state.join("status.json"))["tick"], json!(1));
        assert_eq!(status_lines(&scratch), Vec::<String>::new());
    }

    /// SURVEY-WRITES-NOTHING over a fixed run: three ticks over a table holding one shard record read the census
    /// and both shards and list the zone each tick without one write; a second process meanwhile finds the state
    /// directory locked and exits 4; a SIGTERM or a SIGINT delivered during the third tick ends the process with
    /// exit 0 after that tick's store reads and its status, with no fourth tick; and each tick published its
    /// status.
    #[test]
    fn a_fixed_run_writes_nothing_and_exits_0_after_the_tick_a_stop_signal_interrupts() {
        for (signal, name) in [(libc::SIGTERM, "sigterm"), (libc::SIGINT, "sigint")] {
            let scratch = Scratch::new(name);
            let began_us = wall_us();
            let mut child = spawn(&scratch, "steady");
            await_pause(&scratch, &mut child);
            let second = command("init", &scratch.path().join("config.json"));
            assert_eq!(second.status.code(), Some(4), "{}", stderr(&second));
            assert!(
                stderr(&second).contains("another process holds the directory's lock"),
                "{}",
                stderr(&second)
            );
            std::thread::sleep(Duration::from_millis(100));
            child.signal(signal);
            let code = exit_code(&mut child);
            let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
            assert_eq!(code, Some(0), "{name}: {log}");
            assert!(
                log.contains(&format!("tick {PAUSED_TICK} took "))
                    && log.contains("longer than tick_us (50000 us)"),
                "{name}: {log}"
            );
            let opens = "kestrike-reconciler: zone=1 name=zz-fixture-1a writer=900; times in force, in microseconds and in seconds: \
                         report_period_us=3000001 (3.000001 s), tick_us=50000 (0.05 s), ";
            assert!(log.starts_with(opens), "{name}: {log}");
            assert_eq!(log.matches("times in force").count(), 1, "{name}: {log}");
            assert_eq!(
                log.lines().nth(1),
                Some(&*opened(&scratch)),
                "{name}: {log}"
            );
            assert_eq!(log.matches("opened, TableId").count(), 1, "{name}: {log}");

            let (exit, calls) = calls(&scratch);
            assert_eq!(exit, json!("Stopped"));
            assert!(
                calls.iter().all(|call| !call.starts_with("PutItem")),
                "{calls:?}"
            );
            let listed = ["standbys", "shard", "volume", "replacement"];
            for key in calls
                .iter()
                .filter_map(|call| call.strip_prefix("GetItem "))
            {
                let kind = key.split('#').next().unwrap();
                assert!(
                    listed.contains(&kind),
                    "{name}: the run read {key}, a record kind with no line in the binary's --version answer"
                );
            }
            let listings = |action: &str| calls.iter().filter(|call| *call == action).count();
            assert_eq!(listings("DescribeVolumes"), PAUSED_TICK, "{calls:?}");
            assert_eq!(listings("DescribeInstanceStatus"), PAUSED_TICK, "{calls:?}");
            let last = calls
                .iter()
                .rposition(|call| call == "DescribeVolumes")
                .unwrap();
            let after = &calls[last + 1..];
            for read in ["GetItem standbys#1", "GetItem shard#1", "GetItem shard#2"] {
                assert!(
                    after.iter().any(|call| call == read),
                    "{name}: {read} in {after:?}"
                );
            }
            published_each_tick(&scratch, began_us);
        }
    }

    #[test]
    fn a_tick_adds_the_stage_of_its_first_lost_call_to_the_line_of_its_failed_store_reads() {
        let scratch = Scratch::new("faulted-shards");
        let mut child = spawn(&scratch, "faulted-shards");
        await_pause(&scratch, &mut child);
        child.signal(libc::SIGTERM);
        assert_eq!(exit_code(&mut child), Some(0));
        let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
        let named: Vec<&str> = (log.lines())
            .filter(|line| line.contains(": store:"))
            .collect();
        let failed = |tick: usize| {
            let shard = 2 - tick % 2;
            format!(
                "kestrike-reconciler: tick {tick}: store: GetItem of shard#{shard} returned Unsent; 4 reads of this \
                 source failed in the tick"
            )
        };
        let lost = "; the first call that ended before a complete reply: Fault { action: \"GetItem\", stage: \
                    Connect, step: lookup, kind: TimedOut, elapsed: 1s }";
        let expected: Vec<String> = (1..=PAUSED_TICK)
            .map(|tick| match tick {
                FAULTED_TICK => failed(tick) + lost,
                _ => failed(tick),
            })
            .collect();
        assert_eq!(named, expected, "{log}");
        assert!(!log.contains("store calls that ended"), "{log}");
    }

    #[test]
    fn a_run_prints_the_schema_it_seals_once_ahead_of_its_first_status_line() {
        let scratch = Scratch::new("schema-line");
        let mut child = spawn(&scratch, "steady");
        await_pause(&scratch, &mut child);
        child.signal(libc::SIGTERM);
        assert_eq!(exit_code(&mut child), Some(0));
        let stdout = fs::read_to_string(scratch.path().join("stdout")).unwrap();
        let printed: Vec<&str> = (stdout.lines())
            .filter_map(|line| line.split_once("status_schema="))
            .map(|(_, schema)| schema)
            .collect();
        assert_eq!(printed, [SCHEMA.to_string()], "{stdout}");
        let at = |mark: &str| stdout.find(mark).unwrap();
        assert!(at("status_schema=") < at("tick="), "{stdout}");
        let state = scratch.path().join("state");
        for sealed in [
            scratch.path().join("sealed-1"),
            scratch.path().join("sealed-2"),
            state.join("status.sealed"),
        ] {
            let bytes = fs::read(&sealed).unwrap();
            assert_eq!(bytes[..4], *b"RSTS", "{}", sealed.display());
            assert_eq!(bytes[4..6], SCHEMA.to_be_bytes(), "{}", sealed.display());
        }
    }

    #[test]
    fn a_run_names_its_zone_and_its_writer_on_its_first_line_and_on_no_other() {
        for writer in [900_u64, 4407] {
            let scratch = Scratch::new(&format!("run-names-{writer}"));
            let config = scratch.config(|config| {
                config["tick_us"] = json!(50_000);
                config["report_period_us"] = json!(3_000_001);
                config["writer"] = json!(writer);
            });
            let init = command("init", &config);
            assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
            let mut child = start(&scratch, "steady");
            await_pause(&scratch, &mut child);
            child.signal(libc::SIGTERM);
            assert_eq!(exit_code(&mut child), Some(0));
            let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
            let opens = format!(
                "kestrike-reconciler: zone=1 name=zz-fixture-1a writer={writer}; times in force, in "
            );
            assert!(log.starts_with(&opens), "{log}");
            assert_eq!(log.matches("writer=").count(), 1, "{log}");
            let sealed = fs::read(scratch.path().join("state").join("status.sealed")).unwrap();
            assert_eq!(
                sealed[6..14],
                writer.to_be_bytes(),
                "the sealed header's writer"
            );
        }
    }

    /// Each of the three ticks printed one status line and published a document and a sealed status that the
    /// status reader accepts in sequence, whose zone part counts the document's shards, classes, blockers, sources,
    /// census and warm-up hold. Each document's `overran` holds when its duration passes the 50 ms `tick_us`, and the
    /// paused tick, which standard error names as longer than `tick_us`, reads `overran`.
    ///
    /// The rows of each class number what the sealed part's `classes` holds for the same tick. The scenario reaches
    /// two classes, `Silent` and `Fresh`: the service's report source answers for no host, so no owner entry classes
    /// a row here, and the comparison for `Blocked` holds no row of that class against a sealed count of 0.
    ///
    /// Each seal uses its document's `observed_at_us` as its stamp unless the wall clock moves backward, in which
    /// case the seal retains the previous stamp. Each `observed_at_us` is a wall-clock reading: it lies within
    /// [`WALL_STEP_US`] below the parent's reading before the run, a bound a reading of the loop's clock, which
    /// counts from the host's boot, stays far under.
    fn published_each_tick(scratch: &Scratch, began_us: u64) {
        let lines = status_lines(scratch);
        assert_eq!(lines.len(), PAUSED_TICK, "{lines:?}");
        for (at, line) in lines.iter().enumerate() {
            let tick = at + 1;
            assert!(
                line.starts_with(&format!("tick={tick} zone=1 shards=2 ")),
                "{line}"
            );
            assert!(line.ends_with("client=Admitted"), "{line}");
            assert!(line.contains(" owed=0 "), "{line}");
            assert!(line.contains(" limits=- "), "{line}");
        }
        let state = scratch.path().join("state");
        let key = StatusKey::derive(&[0x99; 32]);
        let mut reader = StatusReader::default();
        let mut stamped_us = 0;
        for tick in 1..=PAUSED_TICK {
            let (document, sealed) = match tick {
                PAUSED_TICK => (state.join("status.json"), state.join("status.sealed")),
                _ => (
                    scratch.path().join(format!("status-{tick}.json")),
                    scratch.path().join(format!("sealed-{tick}")),
                ),
            };
            let document = read_json(&document);
            let sealed = fs::read(sealed).unwrap();
            let status =
                (reader.accept(&sealed, |host| (host.get() == 900).then_some(key))).unwrap();
            assert_eq!(document["format"], json!(14));
            assert_eq!(document["status_schema"], json!(SCHEMA), "{document}");
            assert_eq!(
                document["unit_holders"].as_array().map(Vec::len),
                document["inflight"].as_u64().map(|_| 0),
                "neither shard holds a unit or takes a reservation: {document}"
            );
            let rows = document["shards"].as_array().unwrap();
            let unlimited = |row: &Value| row.get("limit") == Some(&Value::Null);
            assert!(rows.iter().all(unlimited), "{document}");
            assert_eq!(
                document["owed"],
                json!(0),
                "a loop that runs the survey alone holds no abandon: {document}"
            );
            assert_eq!(document["gate"], Value::Null);
            assert_eq!(document["tick"], json!(tick));
            assert_eq!(document["client"], json!("Admitted"));
            assert_eq!(document["directory_version"], json!(1));
            let observed_us = document["observed_us"].as_u64().unwrap();
            let ended_us = document["ended_us"].as_u64().unwrap();
            assert!(ended_us >= observed_us, "{document}");
            assert_eq!(
                document["overran"],
                json!(ended_us - observed_us > 50_000),
                "{document}"
            );
            if tick == PAUSED_TICK {
                assert_eq!(document["overran"], json!(true), "{document}");
            }
            let observed_at_us = document["observed_at_us"].as_u64().unwrap();
            assert!(
                observed_at_us >= began_us.saturating_sub(WALL_STEP_US),
                "{document}"
            );
            assert_eq!(status.sealed_at_us, observed_at_us.max(stamped_us));
            stamped_us = status.sealed_at_us;
            let shards = document["shards"].as_array().unwrap();
            // Shard 1's record names volume `vol-0a`, whose record the table lacks, so the shard reads unobserved
            // from the store with a blocker, and shard 2 has no record.
            assert_eq!(
                (
                    &shards[0]["state"],
                    &shards[0]["source"],
                    &shards[0]["blocker"]
                ),
                (
                    &json!("Unobserved"),
                    &json!("Store"),
                    &json!("StoreUnavailable")
                ),
                "{document}"
            );
            assert_eq!(shards[0]["ticks"], json!(tick), "{document}");
            assert_eq!(shards[1].get("ticks"), None, "{document}");
            assert_eq!(shards[1]["state"], json!("Initial"), "{document}");
            assert_eq!(
                (&shards[0]["class"], &shards[1]["class"]),
                (&json!("Silent"), &json!("Fresh")),
                "{document}"
            );
            assert_eq!(status.sequence, tick as u64);
            let [part] = &status.zones[..] else {
                panic!("{status:?}");
            };
            assert_eq!(part.zone, Zone(1));
            assert_eq!(part.tick, tick as u64);
            assert_eq!(part.classes.iter().sum::<u32>() as usize, shards.len());
            assert_eq!(document["part"], part::view(part), "{document}");
            for (class, counted) in CLASSES.iter().zip(part.classes) {
                let named = json!(format!("{class:?}"));
                let rows = shards.iter().filter(|shard| shard["class"] == named);
                assert_eq!(rows.count(), counted as usize, "{class:?}: {document}");
            }
            assert_eq!(
                document["unnamed_volumes"],
                json!(part.unnamed_volumes),
                "{document}"
            );
            assert!(
                shards.iter().all(|shard| shard["closed"].is_null()),
                "{document}"
            );
            for blocker in Blocker::ALL {
                let named = json!(format!("{blocker:?}"));
                let counted = shards
                    .iter()
                    .filter(|shard| shard["blocker"] == named)
                    .count();
                assert_eq!(
                    part.blockers[blocker.position()] as usize,
                    counted,
                    "{blocker:?}"
                );
            }
            let complete = &document["complete"];
            let flags = part.flags;
            assert_eq!(
                [flags.reports, flags.instances, flags.volumes, flags.store],
                ["reports", "instances", "volumes", "store"]
                    .map(|source| complete[source] == json!(true))
            );
            assert!(
                !flags.reports,
                "the service's report source answers for no host"
            );
            let census = match part.census {
                Members::Unavailable => Value::Null,
                Members::Known { used, limit } => {
                    assert_eq!(json!(limit), document["cap"]);
                    json!(used)
                }
            };
            assert_eq!(census, document["census"]);
            assert_eq!(flags.warm_up, document["holds"]["warm_up"] == json!(true));
        }
    }

    /// Each tick rereads the directory file: a broken file leaves the next tick's shards `Unobserved` from the
    /// directory with the failed check on standard error, a successor version is admitted, and the same version
    /// with another listing reads `Unobserved` from succession with the refusal `Version` and no in-flight or
    /// verdict counts; the run goes on through all three and stops on SIGTERM with exit 0.
    ///
    /// Each document's rows carry the classes of its own tick. Shard 2, which has no record, reads `Fresh` under an
    /// admitted directory and `Silent` on a tick that admits none, so across the three documents its class goes
    /// `Silent`, `Fresh`, `Silent` while shard 1 stays `Silent`: a class kept from an earlier tick would show on
    /// the row whose state changed. Each of the three is the document of the tick on which the directory changed,
    /// the first tick whose status line shows the change, read by that line's `tick`: on a later tick's document a
    /// class kept from the tick before would read as the tick's own. Each row is read with its shard's number, so
    /// a class printed on the other shard's row does not pass.
    #[test]
    fn each_tick_rereads_the_directory_and_reports_a_refused_one_unobserved() {
        let classes = |document: &Value| {
            let rows = document["shards"].as_array().unwrap().iter();
            rows.map(|row| {
                (
                    row["shard"].clone(),
                    row["state"].clone(),
                    row["class"].clone(),
                )
            })
            .collect::<Vec<_>>()
        };
        let unread = |shard: u32| (json!(shard), json!("Unobserved"), json!("Silent"));
        let scratch = Scratch::new("directory");
        let mut child = spawn(&scratch, "directory");
        let first = await_line(&scratch, 0, |_| true);
        let file = scratch.path().join("directory.json");
        let digest = |version: u64| json!({ "version": version, "sha256": sha256sum(&file) });
        let first_held = digest(1);
        let document = document_at(&scratch, first);
        assert_eq!(document["directory_held"], first_held, "{document}");
        scratch.write("directory.json", "{}");
        let broken = await_line(&scratch, first + 1, |line| {
            line.contains("states=Unobserved:2")
        });
        let document = document_at(&scratch, broken);
        assert_eq!(document["directory_version"], Value::Null, "{document}");
        assert_eq!(classes(&document), [unread(1), unread(2)], "{document}");
        let empty_object = "44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a";
        assert_eq!(sha256sum(&file), empty_object);
        let syntax = json!({ "outcome": "refused", "check": "Syntax", "sha256": empty_object });
        assert_eq!(document["directory_read"], syntax, "{document}");
        assert_eq!(document["directory_held"], first_held, "{document}");
        let line_of = |document: &Value, text: &str| {
            let (tick, file) = (&document["tick"], file.display());
            let line = format!("kestrike-reconciler: tick {tick}: directory file {file}: {text}");
            let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
            assert!(log.lines().any(|printed| printed == line), "{line}: {log}");
        };
        line_of(&document, "missing field `format` at line 1 column 2");
        scratch.directory(|directory| directory["version"] = json!(2));
        let second_held = digest(2);
        let admitted = await_line(&scratch, broken + 1, |line| {
            line.contains("states=Initial:1,Unobserved:1")
        });
        let document = document_at(&scratch, admitted);
        assert_eq!(document["directory_version"], json!(2), "{document}");
        let second = json!({ "outcome": "admitted", "version": 2 });
        assert_eq!(document["directory_read"], second, "{document}");
        assert_eq!(document["directory_held"], second_held, "{document}");
        let fresh = (json!(2), json!("Initial"), json!("Fresh"));
        assert_eq!(classes(&document), [unread(1), fresh], "{document}");
        let named = format!(
            "directory file {}: admitted",
            scratch.path().join("directory.json").display()
        );
        let admissions = || {
            let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
            let lines = log.lines().filter_map(|line| {
                let at = line.find(&named)?;
                Some(line[at + named.len()..].to_owned())
            });
            lines.collect::<Vec<_>>()
        };
        let both = [
            " version 1 as this run's first directory, compared with no earlier directory",
            ": version 1 -> 2; 2 of at most 4096 hosts listed",
        ];
        scratch.directory(|directory| {
            directory["version"] = json!(2);
            directory["zone_hold"] = json!(true);
        });
        let refused = await_line(&scratch, admitted + 1, |line| {
            line.contains("states=Unobserved:2")
        });
        let document = document_at(&scratch, refused);
        assert_eq!(
            (
                &document["shards"][0]["source"],
                &document["shards"][0]["error"]
            ),
            (&json!("Succession"), &json!("Version")),
            "{document}"
        );
        assert_eq!(classes(&document), [unread(1), unread(2)], "{document}");
        assert_eq!(document["directory_version"], Value::Null, "{document}");
        assert_eq!(document["inflight"], Value::Null, "{document}");
        assert_eq!(document["verdicts"], Value::Null, "{document}");
        let version =
            json!({ "outcome": "refused", "succession": "Version", "sha256": sha256sum(&file) });
        assert_eq!(document["directory_read"], version, "{document}");
        assert_eq!(document["directory_held"], second_held, "{document}");
        let rule = "the loop admits that listing and its report and request keys at its `version`, or a higher \
                    `version` that keeps every host it listed, with its instance and zone, and every retired host \
                    retired";
        let succession = format!(
            "kestrike-reconciler: tick {}: directory file {}: refused by succession (Version) over the directory \
             last admitted, so the tick read no store record; {rule}",
            document["tick"],
            file.display()
        );
        let behind_change = || {
            let printed = status_lines(&scratch).len();
            let at = await_line(&scratch, printed + 1, |_| true);
            document_at(&scratch, at)
        };
        fs::remove_file(&file).unwrap();
        let document = behind_change();
        let absent = json!({ "outcome": "unread", "kind": "NotFound" });
        assert_eq!(document["directory_read"], absent, "{document}");
        assert_eq!(document["directory_held"], second_held, "{document}");
        assert_eq!(document["directory_version"], Value::Null, "{document}");
        line_of(&document, "No such file or directory (os error 2)");
        scratch.directory(|directory| {
            directory["version"] = json!(3);
            directory["zone"] = json!(2);
        });
        let document = behind_change();
        let foreign = json!({ "outcome": "refused", "check": "Zone", "sha256": sha256sum(&file) });
        assert_eq!(document["directory_read"], foreign, "{document}");
        assert_eq!(document["directory_version"], Value::Null, "{document}");
        assert_eq!(classes(&document), [unread(1), unread(2)], "{document}");
        line_of(&document, "zone 2, the configuration's zone is 1");
        fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o640)).unwrap();
        let document = behind_change();
        let shared = json!({ "outcome": "refused", "check": "Shared", "sha256": null });
        assert_eq!(document["directory_read"], shared, "{document}");
        assert_eq!(document["directory_held"], second_held, "{document}");
        let private =
            "a key file must belong to this process's user and grant no group or other permission";
        line_of(&document, private);
        child.signal(libc::SIGTERM);
        assert_eq!(exit_code(&mut child), Some(0));
        let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
        let refusals = log
            .lines()
            .find(|line| line.contains("refused by succession"));
        assert_eq!(refusals, Some(succession.as_str()), "{log}");
        assert_eq!(admissions(), both);
        let (_, calls) = calls(&scratch);
        assert!(
            calls.iter().all(|call| !call.starts_with("PutItem")),
            "{calls:?}"
        );
    }

    /// The shared file preserves the relative order of status lines and diagnostics for `ahead_of`.
    #[test]
    fn a_late_start_and_a_failed_check_print_ahead_of_the_status_line_and_a_refusal_behind_it() {
        let scratch = Scratch::new("one-sink");
        let config = configure(&scratch);
        let init = command("init", &config);
        assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
        let mut command = child_command(&scratch, "late", Stdio::null());
        let sink = fs::File::create(scratch.path().join("stdout")).unwrap();
        command.stdout(sink.try_clone().unwrap()).stderr(sink);
        let mut child = ServiceChild(command.spawn().unwrap());
        let first = await_line(&scratch, 0, |_| true);
        scratch.write("directory.json", "{}");
        let broken = await_line(&scratch, first + 1, |line| {
            line.contains("states=Unobserved:2")
        });
        await_line(&scratch, broken + 1, |_| true);
        scratch.directory(|directory| directory["version"] = json!(2));
        let admitted = await_line(&scratch, broken + 1, |line| {
            line.contains("states=Initial:1,Unobserved:1")
        });
        scratch.directory(|directory| {
            directory["version"] = json!(2);
            directory["zone_hold"] = json!(true);
        });
        let refused = await_line(&scratch, admitted + 1, |line| {
            line.contains("states=Unobserved:2")
        });
        await_line(&scratch, refused + 2, |_| true);
        child.signal(libc::SIGTERM);
        assert_eq!(exit_code(&mut child), Some(0));
        let printed = fs::read_to_string(scratch.path().join("stdout")).unwrap();
        let lines: Vec<&str> = printed.lines().collect();
        let statuses: Vec<usize> = (0..lines.len())
            .filter(|&at| lines[at].contains("tick="))
            .collect();
        let file = scratch.path().join("directory.json");
        let ahead_of = |status: usize, tick_of: usize, text: &str| {
            let (_, number) = lines[statuses[tick_of]].split_once("tick=").unwrap();
            let number = number.split_once(' ').unwrap().0;
            let line = format!(
                "kestrike-reconciler: tick {number}: directory file {}: {text}",
                file.display()
            );
            lines[statuses[status - 1] + 1..statuses[status]]
                .iter()
                .any(|printed| printed.starts_with(&line))
        };
        let mut ahead_of_third = lines[statuses[1]..statuses[2]].iter();
        let gap = "kestrike-reconciler: tick started ";
        assert!(
            ahead_of_third.any(|line| line.starts_with(gap)),
            "{printed}"
        );
        let check = "missing field `format` at line 1 column 2";
        assert!(ahead_of(broken, broken, check), "{printed}");
        assert!(ahead_of(broken + 1, broken + 1, check), "{printed}");
        assert!(!ahead_of(admitted, admitted, check), "{printed}");
        let refusal = "refused by succession (Version) over the directory last admitted";
        assert!(!ahead_of(refused, refused, refusal), "{printed}");
        assert!(ahead_of(refused + 1, refused, refusal), "{printed}");
        assert!(ahead_of(refused + 2, refused + 1, refusal), "{printed}");
        let admission = format!(
            "kestrike-reconciler: directory file {}: admitted: version 1 -> 2",
            file.display()
        );
        let place = (lines.iter()).position(|line| line.starts_with(&admission));
        let behind = statuses[admitted]..statuses[admitted + 1];
        assert!(place.is_some_and(|at| behind.contains(&at)), "{printed}");
    }

    #[test]
    fn a_directory_file_replaced_behind_a_ticks_stamp_is_the_file_that_tick_reads() {
        let scratch = Scratch::new("stamped");
        let mut child = spawn(&scratch, "stamped");
        let second = await_line(&scratch, 1, |_| true);
        let document = document_at(&scratch, second);
        child.signal(libc::SIGTERM);
        assert_eq!(exit_code(&mut child), Some(0));
        let stamp = fs::read_to_string(scratch.path().join("stamp")).unwrap();
        let stamp: u64 = stamp.parse().unwrap();
        let read = json!({ "outcome": "admitted", "version": 2 });
        assert_eq!(
            (
                &document["tick"],
                &document["observed_at_us"],
                &document["directory_read"]
            ),
            (&json!(2), &json!(stamp), &read),
            "{document}"
        );
    }

    #[test]
    fn each_document_names_its_run_by_its_invocation_its_directory_path_and_the_loops_bounds() {
        const ID: &str = "00112233445566778899aabbccddeeff";
        type Case = (
            &'static str,
            Option<&'static str>,
            fn(&mut Value),
            Value,
            [u64; 2],
        );
        let cases: [Case; 3] = [
            (
                "run-set",
                Some(ID),
                |_| {},
                json!(ID),
                [900_000_000, 300_000_000],
            ),
            (
                "run-none",
                None,
                |config| config["detach_settle_us"] = json!(400_000_000),
                Value::Null,
                [1_200_000_000, 400_000_000],
            ),
            (
                "run-malformed",
                Some("00112233445566778899AABBCCDDEEFF"),
                |config| config["debt_max_us"] = json!(1_000_000_000),
                Value::Null,
                [1_000_000_000, 300_000_000],
            ),
        ];
        for (name, invocation, edit, id, [debt_max_us, detach_settle_us]) in cases {
            let scratch = Scratch::new(name);
            let config = scratch.config(|config| {
                config["tick_us"] = json!(50_000);
                config["report_period_us"] = json!(3_000_001);
                edit(config);
            });
            let init = command("init", &config);
            assert_eq!(init.status.code(), Some(0), "{name}: {}", stderr(&init));
            let stderr = fs::File::create(scratch.path().join("stderr")).unwrap();
            let mut command = child_command(&scratch, "directory", Stdio::from(stderr));
            match invocation {
                Some(value) => command.env("INVOCATION_ID", value),
                None => command.env_remove("INVOCATION_ID"),
            };
            let mut child = ServiceChild(command.spawn().unwrap());
            let first = await_line(&scratch, 0, |_| true);
            let document = document_at(&scratch, first);
            child.signal(libc::SIGTERM);
            assert_eq!(exit_code(&mut child), Some(0), "{name}");
            let directory = scratch.path().join("directory.json");
            let run = json!({
                "invocation": id,
                "directory": directory.to_str().unwrap(),
                "debt_max_us": debt_max_us,
                "detach_settle_us": detach_settle_us,
            });
            assert_eq!(document["run"], run, "{name}: {document}");
        }
    }

    /// WATERMARK: shard 1's record reads at version 1 on the first tick and absent on the second; the client
    /// withdraws under `Regression`, the second tick's status names it `ClientWithdrawn`, and the process exits 3
    /// without a write.
    #[test]
    fn a_store_regression_withdraws_the_client_and_exits_3() {
        let scratch = Scratch::new("regression");
        let mut child = spawn(&scratch, "regression");
        let code = exit_code(&mut child);
        let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
        assert_eq!(code, Some(3), "{log}");
        let (exit, calls) = calls(&scratch);
        assert_eq!(exit, json!("Withdrawn(Regression)"));
        assert!(
            calls.iter().all(|call| !call.starts_with("PutItem")),
            "{calls:?}"
        );
        let reads = calls
            .iter()
            .filter(|call| *call == "GetItem shard#1")
            .count();
        assert_eq!(reads, 2, "{calls:?}");
        assert_eq!(
            calls
                .iter()
                .filter(|call| *call == "DescribeVolumes")
                .count(),
            2
        );
        let lines = status_lines(&scratch);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].ends_with("client=Admitted"), "{}", lines[0]);
        assert!(
            lines[1].ends_with("client=ClientWithdrawn(Regression)"),
            "{}",
            lines[1]
        );
        let document = read_json(&scratch.path().join("state").join("status.json"));
        assert_eq!(document["tick"], json!(2));
        assert_eq!(document["client"], json!("ClientWithdrawn"));
        assert_eq!(document["store_alarm"], json!("Regression"));
        let key = StatusKey::derive(&[0x99; 32]);
        let mut reader = StatusReader::default();
        let mut accept = |path: PathBuf| {
            let bytes = fs::read(path).unwrap();
            reader
                .accept(&bytes, |host| (host.get() == 900).then_some(key))
                .unwrap()
        };
        let first = accept(scratch.path().join("sealed-1"));
        let second = accept(scratch.path().join("state").join("status.sealed"));
        let observed_at_us = document["observed_at_us"].as_u64().unwrap();
        assert_eq!(
            second.sealed_at_us,
            observed_at_us.max(first.sealed_at_us),
            "{document}"
        );
        for (status, tick, alarm) in [
            (first, 1, StoreAlarm::Clear),
            (second, 2, StoreAlarm::Regression),
        ] {
            assert_eq!(status.sequence, tick);
            let [part] = &status.zones[..] else {
                panic!("{status:?}");
            };
            assert_eq!((part.zone, part.tick), (Zone(1), tick));
            assert_eq!(part.store.alarm, alarm);
        }
    }

    #[test]
    fn a_status_that_fails_to_publish_exits_4_without_its_line() {
        let scratch = Scratch::new("unpublished");
        let mut child = spawn(&scratch, "unpublished");
        let code = exit_code(&mut child);
        let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
        assert_eq!(code, Some(4), "{log}");
        let exit = calls(&scratch).0;
        let exit = exit.as_str().unwrap();
        assert!(
            exit.starts_with("State(") && exit.contains("status.json: "),
            "{exit}"
        );
        assert_eq!(status_lines(&scratch).len(), 1);
        let document = read_json(&scratch.path().join("state").join("status.json"));
        assert_eq!(document["tick"], json!(1));
    }

    /// A file system that has no room for one tick's files and has room again at the next tick ends no run. The tick
    /// with no room raised a mark ahead of its publish, and the `watermark` holds it behind that tick; the two status
    /// files are the ones of the tick before, and no staged file stays beside them. It says on standard error that
    /// its status did not publish and prints no status line. The next tick publishes both files, and a reader that
    /// took the seal of the tick before takes that one's. The file size limit stands in for the full file system.
    #[test]
    fn a_tick_that_finds_no_room_for_its_status_leaves_the_next_tick_to_publish() {
        let scratch = Scratch::new("roomless");
        let init = command("init", &configure(&scratch));
        assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
        let mut child = start_with(&scratch, "roomless", Stdio::piped());
        let code = exit_code(&mut child);
        let (exit, _) = calls(&scratch);
        assert_eq!((code, exit), (Some(0), json!("Stopped")));
        let log = std::io::read_to_string(child.0.stderr.take().unwrap()).unwrap();
        let unpublished = "kestrike-reconciler: the tick's status did not publish: status.json: File too large \
                           (os error 27)\n";
        assert_eq!(log.matches(unpublished).count(), 1, "{log}");
        let slow = log.lines().find_map(|line| {
            line.strip_prefix("kestrike-reconciler: tick 2 tried to publish its status for ")
        });
        let (took_us, bound) =
            (slow.and_then(|line| line.split_once(" us, "))).unwrap_or_else(|| panic!("{log}"));
        assert_eq!(bound, "longer than tick_us (50000 us)");
        assert!(took_us.parse::<u64>().unwrap() > 50_000, "{log}");
        assert!(!log.contains("tick 2 published"), "{log}");
        let ticks: Vec<String> = (status_lines(&scratch).iter())
            .map(|line| line.split(' ').next().unwrap().to_owned())
            .collect();
        assert_eq!(ticks, ["tick=1", "tick=3"]);
        let (behind, state) = (
            scratch.path().join("behind-2"),
            scratch.path().join("state"),
        );
        let mut names: Vec<_> = (fs::read_dir(&behind).unwrap())
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort_unstable();
        assert_eq!(names, ["status.json", "status.sealed", "watermark"]);
        let marks = binary(&["marks".as_ref(), behind.join("watermark").as_os_str()]);
        let marks = String::from_utf8(marks.stdout).unwrap();
        assert!(marks.contains("\nshard 1: version 2, "), "{marks}");
        let mut reader = StatusReader::default();
        let key = StatusKey::derive(&[0x99; 32]);
        for (directory, tick) in [(&behind, 1), (&state, 3)] {
            let document = read_json(&directory.join("status.json"));
            assert_eq!(document["tick"], json!(tick), "{document}");
            let bytes = fs::read(directory.join("status.sealed")).unwrap();
            let sealed = reader.accept(&bytes, |_| Some(key)).unwrap();
            assert_eq!(sealed.zones[0].tick, tick);
        }
    }

    /// WATERMARK: a tick whose raise finds no room withdraws the client, so the run exits 3 also where the tick's
    /// publish finds none, and the status files and the `watermark` stay the ones of the tick before.
    #[test]
    fn a_tick_that_finds_no_room_for_its_watermark_exits_3() {
        let scratch = Scratch::new("roomless-raise");
        let init = command("init", &configure(&scratch));
        assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
        let mut child = start_with(&scratch, "roomless-raise", Stdio::piped());
        let code = exit_code(&mut child);
        let log = std::io::read_to_string(child.0.stderr.take().unwrap()).unwrap();
        assert_eq!(code, Some(3), "{log}");
        assert_eq!(calls(&scratch).0, json!("Withdrawn(Log)"));
        assert_eq!(status_lines(&scratch).len(), 1);
        let state = scratch.path().join("state");
        let document = read_json(&state.join("status.json"));
        assert_eq!(document["tick"], json!(1), "{document}");
        let marks = binary(&["marks".as_ref(), state.join("watermark").as_os_str()]);
        let marks = String::from_utf8(marks.stdout).unwrap();
        assert!(marks.contains("\nshard 1: version 1, "), "{marks}");
    }

    /// A publish that fails between its two renames leaves a tick's seal beside the document of the tick before, whose
    /// refusal by succession the run keeps. Each reader of the two files judges the one it reads: the evaluator's
    /// reader and the word `sealed` take the seal as its own tick's, the numbers and the stamps of the two do not
    /// pair, and the next run seals above the seal's stamp and refuses the file that the document keeps refused.
    #[test]
    fn a_seal_beside_the_document_of_the_tick_before_is_read_as_its_own_tick_s() {
        const AHEAD_US: u64 = 3_600_000_000;
        let scratch = Scratch::new("unpaired");
        let config = configure(&scratch);
        let init = command("init", &config);
        assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
        let next = |at: usize| document_at(&scratch, await_line(&scratch, at, |_| true));
        let log = fs::File::create(scratch.path().join("stderr")).unwrap();
        let mut command = child_command(&scratch, "directory", Stdio::from(log));
        command.env(AHEAD, AHEAD_US.to_string());
        let mut child = ServiceChild(command.spawn().unwrap());
        next(0);
        scratch.directory(|directory| directory["zone_hold"] = json!(true));
        let kept = |document: &Value| document["directory_refused"] != Value::Null;
        let before = (1..100).map(next).find(kept).unwrap();
        let after = (1..100)
            .map(next)
            .find(|later| later["tick"].as_u64() > before["tick"].as_u64());
        assert!(after.is_some());
        child.signal(libc::SIGTERM);
        assert_eq!(exit_code(&mut child), Some(0));
        let state = scratch.path().join("state");
        let tick = read_json(&state.join("status.json"))["tick"].clone();
        fs::write(state.join("status.json"), before.to_string()).unwrap();

        let bytes = fs::read(state.join("status.sealed")).unwrap();
        let key = StatusKey::derive(&[0x99; 32]);
        let mut reader = StatusReader::default();
        let seal = reader.accept(&bytes, |_| Some(key)).unwrap();
        assert_eq!(json!(seal.zones[0].tick), tick);
        let shown = binary(&[
            "sealed".as_ref(),
            "--config".as_ref(),
            config.as_os_str(),
            "--field".as_ref(),
            "zones.tick".as_ref(),
        ]);
        assert_eq!(
            String::from_utf8(shown.stdout).unwrap().trim(),
            tick.to_string()
        );
        assert_ne!(before["tick"], tick);
        assert_ne!(before["observed_at_us"], json!(seal.sealed_at_us));

        let mut child = start_again(&scratch, "directory");
        let first = next(0);
        child.signal(libc::SIGTERM);
        assert_eq!(exit_code(&mut child), Some(0));
        assert_eq!(first["directory_refused"], before["directory_refused"]);
        assert_eq!(first["directory_version"], Value::Null, "{first}");
        let bytes = fs::read(state.join("status.sealed")).unwrap();
        let later = reader.accept(&bytes, |_| Some(key)).unwrap();
        assert_eq!(later.sealed_at_us, seal.sealed_at_us + 1);
    }

    /// Tick 2 logs its succession refusal once and exits before printing its status line: publication fails at the
    /// rename of `status.json`, after the rename of `status.sealed`, or the closing clock read fails before both.
    #[test]
    fn a_refusal_by_succession_is_named_once_on_a_tick_that_prints_no_status_line() {
        for (scenario, code, sealed) in [("relisted-unpublished", 4, 2), ("relisted-clock", 1, 1)] {
            let scratch = Scratch::new(scenario);
            let mut child = spawn(&scratch, scenario);
            let exit = exit_code(&mut child);
            let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
            assert_eq!(exit, Some(code), "{scenario}: {log}");
            assert_eq!(status_lines(&scratch).len(), 1, "{scenario}: {log}");
            let refusal = format!(
                "kestrike-reconciler: tick 2: directory file {}: refused by succession (Version) over ",
                scratch.path().join("directory.json").display()
            );
            assert_eq!(log.matches(&refusal).count(), 1, "{scenario}: {log}");
            let bytes = fs::read(scratch.path().join("state").join("status.sealed")).unwrap();
            let key = StatusKey::derive(&[0x99; 32]);
            let status = StatusReader::default().accept(&bytes, |_| Some(key));
            assert_eq!(status.unwrap().zones[0].tick, sealed, "{scenario}");
        }
    }

    #[test]
    fn a_withdrawing_tick_whose_status_fails_to_publish_exits_3() {
        let scratch = Scratch::new("withdrawn-unpublished");
        let mut child = spawn(&scratch, "withdrawn-unpublished");
        let code = exit_code(&mut child);
        let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
        assert_eq!(code, Some(3), "{log}");
        assert!(
            log.contains("the tick's status did not publish: status.json: "),
            "{log}"
        );
        assert_eq!(calls(&scratch).0, json!("Withdrawn(Regression)"));
        assert_eq!(status_lines(&scratch).len(), 1);
    }

    /// A clock read that fails at the end of a tick after which the client reads admitted exits 1 without that
    /// tick's status.
    #[test]
    fn a_clock_that_fails_to_read_after_an_admitted_tick_exits_1() {
        let scratch = Scratch::new("clock");
        let mut child = spawn(&scratch, "clock");
        let code = exit_code(&mut child);
        let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
        assert_eq!(code, Some(1), "{log}");
        assert_eq!(
            calls(&scratch).0,
            json!("Open(\"the boot clock: no clock reading\")")
        );
        assert_eq!(status_lines(&scratch).len(), 1);
    }

    /// WATERMARK: a clock read that fails at the end of the withdrawing tick is named on standard error, and the
    /// process exits 3 without that tick's status.
    #[test]
    fn a_withdrawing_tick_whose_clock_fails_to_read_exits_3() {
        let scratch = Scratch::new("withdrawn-clock");
        let mut child = spawn(&scratch, "withdrawn-clock");
        let code = exit_code(&mut child);
        let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
        assert_eq!(code, Some(3), "{log}");
        assert!(
            log.contains("the tick's status did not publish: the boot clock: no clock reading"),
            "{log}"
        );
        assert_eq!(calls(&scratch).0, json!("Withdrawn(Regression)"));
        assert_eq!(status_lines(&scratch).len(), 1);
        let document = read_json(&scratch.path().join("state").join("status.json"));
        assert_eq!(document["tick"], json!(1));
    }

    #[test]
    fn a_restart_over_the_raised_watermark_withdraws_on_its_first_tick() {
        let scratch = Scratch::new("restart");
        let mut first = spawn(&scratch, "regression");
        assert_eq!(exit_code(&mut first), Some(3));
        let watermark = scratch.path().join("state").join("watermark");
        let raised = fs::read(&watermark).unwrap();
        assert_ne!(raised, Watermark::default().encode().unwrap());
        let init = command("init", &scratch.path().join("config.json"));
        assert_eq!(init.status.code(), Some(4), "{}", stderr(&init));
        assert_eq!(fs::read(&watermark).unwrap(), raised);
        let mut second = start(&scratch, "absent");
        let log = || fs::read_to_string(scratch.path().join("stderr")).unwrap();
        assert_eq!(exit_code(&mut second), Some(3), "{}", log());
        let (exit, logged) = calls(&scratch);
        assert_eq!(exit, json!("Withdrawn(Regression)"));
        let ticks = logged
            .iter()
            .filter(|call| *call == "DescribeVolumes")
            .count();
        assert_eq!(ticks, 1, "{logged:?}");

        // Each run numbers its first tick 1, so the restart's seal and the first run's tick-1 document agree on
        // `tick`. The timestamps distinguish the two runs.
        let state = scratch.path().join("state");
        let earlier = read_json(&scratch.path().join("status-1.json"));
        let document = read_json(&state.join("status.json"));
        let sealed = fs::read(state.join("status.sealed")).unwrap();
        let key = StatusKey::derive(&[0x99; 32]);
        let status = StatusReader::default()
            .accept(&sealed, |host| (host.get() == 900).then_some(key))
            .unwrap();
        let [part] = &status.zones[..] else {
            panic!("{status:?}");
        };
        assert_eq!(part.tick, 1);
        assert_eq!(document["tick"], json!(1));
        assert_eq!(earlier["tick"], json!(1));
        assert_eq!(json!(status.sealed_at_us), document["observed_at_us"]);
        assert_ne!(json!(status.sealed_at_us), earlier["observed_at_us"]);

        let control = Scratch::new("restart-control");
        let mut child = spawn(&control, "absent");
        await_pause(&control, &mut child);
        child.signal(libc::SIGTERM);
        assert_eq!(exit_code(&mut child), Some(0));
        assert_eq!(calls(&control).0, json!("Stopped"));
    }

    /// The running loop continues to print consecutive tick numbers after the configuration replacement.
    #[test]
    fn a_file_of_another_format_put_under_a_running_loop_ends_its_next_start_at_exit_2() {
        let rows = [
            (libc::SIGTERM, "rewritten-stop", 3, "a format other than 2"),
            (
                libc::SIGKILL,
                "rewritten-kill",
                1,
                "format 1, expected 2, which states no `replacement`",
            ),
        ];
        for (signal, name, format, refusal) in rows {
            let scratch = Scratch::new(name);
            let mut child = spawn(&scratch, "directory");
            let config = scratch.path().join("config.json");
            await_line(&scratch, 0, |_| true);
            let mut other = read_json(&config);
            other["format"] = json!(format);
            scratch.write("config.json", &other.to_string());
            let printed = status_lines(&scratch).len();
            let until = Instant::now() + Duration::from_secs(60);
            let lines = loop {
                let lines = status_lines(&scratch);
                if lines.len() > printed + 11 {
                    break lines;
                }
                assert!(child.running(), "{name}: the loop ended behind the rename");
                assert!(Instant::now() < until, "{name}: no twelve lines in 60 s");
                std::thread::sleep(Duration::from_millis(10));
            };
            // The last line can stand half written; a line with a line behind it is whole.
            for (at, line) in lines[..printed + 11].iter().enumerate() {
                let opens = format!("tick={} zone=1 shards=2 ", at + 1);
                assert!(
                    line.starts_with(&opens) && line.ends_with(" client=Admitted"),
                    "{name}: {line}"
                );
            }
            child.signal(signal);
            let code = exit_code(&mut child);
            let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
            assert_eq!(
                code,
                (signal == libc::SIGTERM).then_some(0),
                "{name}: {log}"
            );
            assert!(!log.contains("configuration"), "{name}: {log}");
            let state = scratch.path().join("state");
            let held = || {
                let mut entries: Vec<_> = fs::read_dir(&state)
                    .unwrap()
                    .map(|entry| {
                        let entry = entry.unwrap();
                        let meta = entry.metadata().unwrap();
                        let bytes = fs::read(entry.path()).unwrap();
                        (
                            entry.file_name(),
                            meta.ino(),
                            meta.modified().unwrap(),
                            bytes,
                        )
                    })
                    .collect();
                entries.sort();
                entries
            };
            let before = held();
            let output = command("run", &config);
            let line = format!(
                "kestrike-reconciler: {}: configuration file: {refusal}\n",
                config.display()
            );
            assert_eq!(output.status.code(), Some(2), "{name}");
            assert!(output.stdout.is_empty(), "{name}: {output:?}");
            assert_eq!(stderr(&output), line, "{name}");
            assert!(
                held() == before,
                "{name}: the refused start changed the state directory"
            );
        }
    }

    #[test]
    fn a_kept_staged_watermark_exits_4_before_the_table_opens_and_stays() {
        let scratch = Scratch::new("staged");
        let mut child = spawn(&scratch, "staged");
        assert_eq!(exit_code(&mut child), Some(4));
        let (exit, calls) = calls(&scratch);
        assert!(
            exit.as_str().unwrap().starts_with("State(Staging"),
            "{exit}"
        );
        assert!(calls.is_empty(), "{calls:?}");
        let staged = fs::read(scratch.path().join("state/watermark.tmp")).unwrap();
        assert_eq!(staged, b"a cut watermark");
    }

    #[test]
    fn a_run_whose_write_back_passes_the_file_size_limit_exits_4_before_the_table_opens() {
        let scratch = Scratch::new("limited");
        let mut child = spawn(&scratch, "limited");
        assert_eq!(exit_code(&mut child), Some(4));
        let (exit, calls) = calls(&scratch);
        assert!(
            exit.as_str().unwrap().starts_with("State(Staging"),
            "{exit}"
        );
        assert!(calls.is_empty(), "{calls:?}");
        let state = scratch.path().join("state");
        assert_eq!(fs::read(state.join("watermark.tmp")).unwrap(), MARKED);
        let recorded = Watermark::default().encode().unwrap();
        assert_eq!(fs::read(state.join("watermark")).unwrap(), recorded);
    }

    #[test]
    fn a_watermark_that_fails_to_load_exits_4_before_the_table_opens() {
        let scratch = Scratch::new("malformed");
        let mut child = spawn(&scratch, "malformed");
        assert_eq!(exit_code(&mut child), Some(4));
        let (exit, calls) = calls(&scratch);
        assert!(exit.as_str().unwrap().starts_with("State("), "{exit}");
        assert!(calls.is_empty(), "{calls:?}");
    }

    #[test]
    fn a_watermark_with_a_second_hard_link_exits_4_before_the_table_opens() {
        let scratch = Scratch::new("linked");
        let mut child = spawn(&scratch, "linked");
        let code = exit_code(&mut child);
        let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
        assert_eq!(code, Some(4), "{log}");
        let (exit, calls) = calls(&scratch);
        assert_eq!(exit, json!("State(Linked)"));
        assert!(calls.is_empty(), "{calls:?}");
        let recorded = Watermark::default().encode().unwrap();
        for name in ["state/watermark", "second-name"] {
            assert_eq!(
                fs::read(scratch.path().join(name)).unwrap(),
                recorded,
                "{name}"
            );
        }
        let undecoded = Scratch::new("linked-malformed");
        let mut child = spawn(&undecoded, "linked-malformed");
        assert_eq!(exit_code(&mut child), Some(4));
        let (exit, calls) = super::calls(&undecoded);
        assert!(
            exit.as_str().unwrap().starts_with("State(Io("),
            "a watermark under two names that fails its decode exits with the decode's error: {exit}"
        );
        assert!(calls.is_empty(), "{calls:?}");
    }

    #[test]
    fn run_refuses_an_input_that_a_link_at_status_json_names_before_the_table_opens() {
        let inputs = [
            ("directory", "directory.json"),
            ("status_key", "status.key"),
        ];
        for (field, input) in inputs {
            for relative in [false, true] {
                let scratch = Scratch::new("aliased-link-run");
                let config = configure(&scratch);
                let init = command("init", &config);
                assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
                let state = scratch.path().join("state");
                let target = match relative {
                    true => Path::new("..").join(input),
                    false => scratch.path().join(input),
                };
                let link = state.join("status.json");
                std::os::unix::fs::symlink(&target, &link).unwrap();
                let mut child = start(&scratch, "regression");
                let code = exit_code(&mut child);
                let (exit, calls) = calls(&scratch);
                let refused = format!("Config(InState(Some({field:?}), {state:?}))");
                assert_eq!(
                    (code, exit, calls),
                    (Some(2), json!(refused), Vec::new()),
                    "{input}, relative {relative}"
                );
                assert_eq!(fs::read_link(&link).unwrap(), target, "{input}");
            }
        }
    }

    #[test]
    fn a_watermark_linked_during_a_run_withdraws_the_client_under_log_and_exits_3() {
        let scratch = Scratch::new("linked-late");
        let mut child = spawn(&scratch, "linked-late");
        let code = exit_code(&mut child);
        let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
        assert_eq!(code, Some(3), "{log}");
        let (exit, calls) = calls(&scratch);
        assert_eq!(exit, json!("Withdrawn(Log)"));
        assert_eq!(calls.first().map(String::as_str), Some("DescribeTable"));
        let named = "kestrike-reconciler: the watermark did not record: the watermark file has more than one hard \
                     link\n";
        assert_eq!(log.matches(UNRECORDED).count(), 1, "{log}");
        assert!(log.contains(named), "{log}");
        let recorded = Watermark::default().encode().unwrap();
        for name in ["state/watermark", "second-name"] {
            assert_eq!(
                fs::read(scratch.path().join(name)).unwrap(),
                recorded,
                "{name}"
            );
        }
    }

    const UNRECORDED: &str = "the watermark did not record";

    #[test]
    fn a_watermark_write_that_the_file_system_refuses_is_named_with_its_error_and_exits_3() {
        use std::io::Read as _;
        let scratch = Scratch::new("refused-write");
        let init = command("init", &configure(&scratch));
        assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
        // `RLIMIT_FSIZE` also fails a write to standard error past the limit in a regular file, so the child
        // writes standard error to a pipe.
        let mut child = start_with(&scratch, "refused", Stdio::piped());
        let mut log = String::new();
        let mut piped = child.0.stderr.take().unwrap();
        piped.read_to_string(&mut log).unwrap();
        let code = exit_code(&mut child);
        assert_eq!(code, Some(3), "{log}");
        let (exit, _) = calls(&scratch);
        assert_eq!(exit, json!("Withdrawn(Log)"));
        let named =
            "kestrike-reconciler: the watermark did not record: File too large (os error 27)\n";
        assert_eq!(log.matches(UNRECORDED).count(), 1, "{log}");
        assert!(log.contains(named), "{log}");
        assert!(!log.contains("did not publish"), "{log}");
        let lines = status_lines(&scratch);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].ends_with("client=ClientWithdrawn(Log)"),
            "{}",
            lines[0]
        );
        let recorded = Watermark::default().encode().unwrap();
        let watermark = scratch.path().join("state").join("watermark");
        assert_eq!(fs::read(watermark).unwrap(), recorded);
    }

    #[test]
    fn a_table_that_fails_to_open_exits_1_before_any_read() {
        for region in ["zz-fixture-1", "zz-other-2"] {
            let scratch = Scratch::new(&format!("unopened-{region}"));
            let config = scratch.config(|config| {
                config["region"] = json!(region);
                config["name"] = json!(format!("{region}a"));
            });
            let init = command("init", &config);
            assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
            let mut child = start(&scratch, "unopened");
            assert_eq!(exit_code(&mut child), Some(1));
            let (exit, calls) = calls(&scratch);
            let named = format!(
                "Open(\"store table \\\"kestrike-store\\\" at dynamodb.{region}.amazonaws.com: DescribeTable \
                 refused\")"
            );
            assert_eq!(exit, json!(named));
            assert_eq!(calls, ["DescribeTable"]);
        }
    }

    /// DIRECTORY-SUCCESSION: a reread with another listing at the admitted `version` is refused on every later
    /// tick. Standard error names the refusal `Version`, and the refused ticks list nothing and read no store
    /// record.
    #[test]
    fn a_relisted_directory_at_the_admitted_version_is_named_on_standard_error_and_reads_nothing() {
        let scratch = Scratch::new("relisted");
        let mut child = spawn(&scratch, "relisted");
        let log = || fs::read_to_string(scratch.path().join("stderr")).unwrap();
        let refusal = format!(
            "directory file {}: refused by succession (Version) over the directory last admitted",
            scratch.path().join("directory.json").display()
        );
        let until = Instant::now() + Duration::from_secs(60);
        while !log().contains(&refusal) {
            assert!(Instant::now() < until, "no refusal line: {}", log());
            assert!(child.running(), "the child exited early: {}", log());
            std::thread::sleep(Duration::from_millis(10));
        }
        child.signal(libc::SIGTERM);
        assert_eq!(exit_code(&mut child), Some(0), "{}", log());
        assert!(
            log().contains(
                "the loop admits that listing and its report and request keys at its `version`"
            ),
            "the refusal names both key kinds a repeat compares: {}",
            log()
        );
        let (exit, calls) = calls(&scratch);
        assert_eq!(exit, json!("Stopped"));
        for call in [
            "DescribeVolumes",
            "GetItem standbys#1",
            "GetItem shard#1",
            "GetItem shard#2",
        ] {
            let count = calls.iter().filter(|logged| *logged == call).count();
            assert_eq!(count, 1, "{call} in {calls:?}");
        }
    }

    #[test]
    fn a_run_refuses_the_file_that_the_run_before_it_refused_by_succession_until_its_bytes_change()
    {
        let scratch = Scratch::new("refused-before");
        let file = scratch.path().join("directory.json");
        let refused_line = |document: &Value| {
            document["directory_read"]["outcome"] == json!("refused")
                && document["directory_version"] == Value::Null
        };
        let next = |at: usize| document_at(&scratch, await_line(&scratch, at, |_| true));
        let mut child = spawn(&scratch, "directory");
        let held = next(0)["directory_held"].clone();
        assert_eq!(held["version"], json!(1));
        scratch.directory(|directory| directory["zone_hold"] = json!(true));
        let read =
            json!({ "outcome": "refused", "succession": "Version", "sha256": sha256sum(&file) });
        let refused = (1..).map(next).find(|document| refused_line(document));
        assert_eq!(refused.unwrap()["directory_read"], read);
        let printed = |text: &str| {
            let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
            log.matches(text).count()
        };
        let first = "admitted version";
        let last_path = scratch.path().join("state").join("status.json");
        let counts = |document: &Value| {
            let part = &document["part"];
            json!([
                part["volumes"]["lost"],
                part["stale_serving"],
                part["stale_oldest_us"]
            ])
        };
        for run in 0..2 {
            child.signal(libc::SIGTERM);
            assert_eq!(exit_code(&mut child), Some(0));
            if run == 0 {
                let mut last: Value =
                    serde_json::from_slice(&fs::read(&last_path).unwrap()).unwrap();
                assert_eq!(counts(&last), json!([0, 0, null]));
                last["part"]["volumes"]["lost"] = json!(2);
                last["part"]["stale_serving"] = json!(1);
                last["part"]["stale_oldest_us"] = json!(7_000_000);
                fs::write(&last_path, last.to_string()).unwrap();
            } else {
                let bytes = fs::read(last_path.with_file_name("status.sealed")).unwrap();
                let key = StatusKey::derive(&[0x99; 32]);
                let sealed = StatusReader::default()
                    .accept(&bytes, |host| (host.get() == 900).then_some(key))
                    .unwrap();
                let part = &sealed.zones[0];
                let lost = part.volumes[health_at(Some(Health::Lost))];
                assert_eq!(
                    (lost, part.stale_serving, part.stale_oldest_us),
                    (2, 1, Some(7_000_000))
                );
            }
            child = start_again(&scratch, "directory");
            for at in 0..2 {
                let document = next(at);
                assert_eq!(document["directory_read"], read, "{run}: {document}");
                assert_eq!(document["directory_held"], held, "{run}: {document}");
                assert_eq!(
                    document["directory_version"],
                    Value::Null,
                    "{run}: {document}"
                );
                assert_eq!(
                    counts(&document),
                    json!([2, 1, 7_000_000]),
                    "{run}: {document}"
                );
            }
            assert_eq!(printed(first), 0, "{run}");
            let line = format!(
                "kestrike-reconciler: tick 1: directory file {}: refused by succession (Version) in the run before \
                 this one, which held version 1, so the tick read no store record; ",
                file.display()
            );
            assert_eq!(printed(&line), 1, "{run}");
        }
        scratch.directory(|directory| directory["version"] = json!(2));
        let admitted = (2..)
            .map(next)
            .find(|document| !refused_line(document))
            .unwrap();
        assert_eq!(admitted["directory_version"], json!(2), "{admitted}");
        let digest = json!({ "version": 2, "sha256": sha256sum(&file) });
        assert_eq!(admitted["directory_held"], digest, "{admitted}");
        assert_eq!(counts(&admitted), json!([0, 0, null]), "{admitted}");
        let kept = admitted.get("directory_refused");
        assert_eq!(kept, Some(&Value::Null), "{admitted}");
        assert_eq!(printed(first), 1);
        child.signal(libc::SIGTERM);
        assert_eq!(exit_code(&mut child), Some(0));
    }

    /// The last tick of the run that refused the file could not read it, so the last document states no refusal by
    /// succession under `directory_read`. The file stands at its name again, with the refused bytes, at the next
    /// start, whose run reads no store record.
    #[test]
    fn a_run_refuses_the_file_that_the_run_before_it_refused_ahead_of_a_tick_that_did_not_read_it()
    {
        let scratch = Scratch::new("refused-ahead");
        let file = scratch.path().join("directory.json");
        let away = scratch.path().join("directory.away");
        let next = |at: usize| document_at(&scratch, await_line(&scratch, at, |_| true));
        let mut child = spawn(&scratch, "directory");
        let held = next(0)["directory_held"].clone();
        scratch.directory(|directory| directory["zone_hold"] = json!(true));
        let refused = |at: &usize| next(*at)["directory_read"]["succession"] == json!("Version");
        let at = (1..100).find(refused).unwrap();
        fs::rename(&file, &away).unwrap();
        let unread = |document: Value| document["directory_read"]["outcome"] == json!("unread");
        assert!((at + 1..at + 100).map(next).any(unread));
        child.signal(libc::SIGTERM);
        assert_eq!(exit_code(&mut child), Some(0));
        fs::rename(&away, &file).unwrap();
        let mut child = start_again(&scratch, "directory");
        let first = next(0);
        child.signal(libc::SIGTERM);
        assert_eq!(exit_code(&mut child), Some(0));
        let read =
            json!({ "outcome": "refused", "succession": "Version", "sha256": sha256sum(&file) });
        assert_eq!(first["directory_read"], read, "{first}");
        assert_eq!(first["directory_held"], held, "{first}");
        assert_eq!(calls(&scratch).1, ["DescribeTable"]);
    }

    /// A refusal outlives the unread ticks of a run that only took it over, with the counts of the run that made it. A
    /// file of other bytes is the next run's first directory and ends the refusal, so a run behind that one admits
    /// the bytes that were refused.
    #[test]
    fn a_refusal_taken_over_outlasts_unread_ticks_and_ends_at_an_admitted_file_of_other_bytes() {
        let scratch = Scratch::new("refused-kept");
        let file = scratch.path().join("directory.json");
        let next = |at: usize| document_at(&scratch, await_line(&scratch, at, |_| true));
        let stop = |mut child: ServiceChild| {
            child.signal(libc::SIGTERM);
            assert_eq!(exit_code(&mut child), Some(0));
        };
        let hold = |directory: &mut Value| directory["zone_hold"] = json!(true);
        let child = spawn(&scratch, "directory");
        let held = next(0)["directory_held"].clone();
        scratch.directory(hold);
        let refusal = json!({ "succession": "Version", "sha256": sha256sum(&file) });
        let refused = |document: Value| document["directory_refused"] == refusal;
        assert!((1..100).map(next).any(refused));
        stop(child);
        let last_path = scratch.path().join("state").join("status.json");
        let mut last = read_json(&last_path);
        last["part"]["volumes"]["lost"] = json!(2);
        last["part"]["stale_serving"] = json!(1);
        last["part"]["stale_oldest_us"] = json!(7_000_000);
        fs::write(&last_path, last.to_string()).unwrap();
        let child = start_again(&scratch, "directory");
        assert_eq!(next(0)["directory_refused"], refusal);
        fs::rename(&file, scratch.path().join("directory.away")).unwrap();
        let gone = |document: &Value| document["directory_read"]["outcome"] == json!("unread");
        let unread = (1..100).map(next).find(gone).unwrap();
        stop(child);
        assert_eq!(unread["directory_refused"], refusal, "{unread}");
        assert_eq!(unread["directory_held"], held, "{unread}");
        let part = &unread["part"];
        let counts = [
            &part["volumes"]["lost"],
            &part["stale_serving"],
            &part["stale_oldest_us"],
        ];
        assert_eq!(json!(counts), json!([2, 1, 7_000_000]), "{unread}");
        let other = |directory: &mut Value| directory["version"] = json!(2);
        for (edit, version) in [(&other as &dyn Fn(&mut Value), 2), (&hold, 1)] {
            scratch.directory(edit);
            let child = start_again(&scratch, "directory");
            await_line(&scratch, 0, |_| true);
            stop(child);
            let last = read_json(&last_path);
            let admitted = json!({ "outcome": "admitted", "version": version });
            assert_eq!(last["directory_read"], admitted, "{last}");
            let kept = last.get("directory_refused");
            assert_eq!(kept, Some(&Value::Null), "{last}");
        }
    }

    #[test]
    fn a_run_names_a_document_of_another_format_and_admits_the_file_that_the_document_reads_refused()
     {
        let scratch = Scratch::new("refused-unread");
        let file = scratch.path().join("directory.json");
        let refused = |document: &Value| document["directory_read"]["outcome"] == json!("refused");
        let next = |at: usize| document_at(&scratch, await_line(&scratch, at, |_| true));
        let mut child = spawn(&scratch, "directory");
        assert_eq!(next(0)["directory_version"], json!(1));
        scratch.directory(|directory| directory["zone_hold"] = json!(true));
        assert!((1..).map(next).any(|document| refused(&document)));
        let last_path = scratch.path().join("state").join("status.json");
        let unread = ": a document states what its loop holds from format 14 on; this run keeps no refusal of the \
                      directory file from the run before it\n";
        let named = format!(
            "kestrike-reconciler: the status document {} is of format 15, and this build reads format 14 to \
             14{unread}",
            last_path.display()
        );
        let kept = format!(
            "kestrike-reconciler: tick 1: directory file {}: refused by succession (Version) in the run before \
             this one, which held version 1, ",
            file.display()
        );
        let first = format!(
            "kestrike-reconciler: directory file {}: admitted version 1 as this run's first directory, compared \
             with no earlier directory\n",
            file.display()
        );
        child.signal(libc::SIGTERM);
        assert_eq!(exit_code(&mut child), Some(0));
        for format in [14, 15] {
            let mut last = read_json(&last_path);
            assert!(refused(&last), "{format}: {last}");
            last["format"] = json!(format);
            fs::write(&last_path, last.to_string()).unwrap();
            let mut child = start(&scratch, "directory");
            await_line(&scratch, 1, |_| true);
            child.signal(libc::SIGTERM);
            assert_eq!(exit_code(&mut child), Some(0));
            let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
            let lines = [named.as_str(), unread, kept.as_str(), first.as_str()]
                .map(|line| log.matches(line).count());
            let document = read_json(&last_path);
            if format == 14 {
                assert_eq!(lines, [0, 0, 1, 0], "{log}");
                assert!(refused(&document), "{document}");
            } else {
                assert_eq!(lines, [1, 1, 0, 1], "{log}");
                assert!(log.find(&named) < log.find(&first), "{log}");
                let admitted = json!({ "outcome": "admitted", "version": 1 });
                assert_eq!(document["directory_read"], admitted, "{document}");
            }
        }
    }

    /// The zone part of each sealed status the child published, in tick order, each accepted by one reader: the
    /// copies of every tick but the last, then the state directory's own file.
    pub(super) fn sealed_parts(
        scratch: &Scratch,
        ticks: usize,
    ) -> Vec<kestrike::failover::report::status::ZonePart> {
        let key = StatusKey::derive(&[0x99; 32]);
        let mut reader = StatusReader::default();
        (1..=ticks)
            .map(|tick| {
                let path = match tick == ticks {
                    true => scratch.path().join("state").join("status.sealed"),
                    false => scratch.path().join(format!("sealed-{tick}")),
                };
                let bytes = fs::read(path).unwrap();
                let status = reader.accept(&bytes, |host| (host.get() == 900).then_some(key));
                let mut status = status.unwrap();
                assert_eq!(status.sequence, tick as u64);
                assert_eq!(status.zones.len(), 1, "{status:?}");
                status.zones.remove(0)
            })
            .collect()
    }

    /// `status-absent`, the catalog row that raises a zone whose statuses stop for its window. The child re-executes
    /// this test binary and calls `run::serve`, the binary's composition, over a fake store table and fake zone
    /// listings. A running service publishes one sealed status a tick, `zones.tick` one higher each, the row's clean
    /// twin, and the default tick period, [`TICK_US`](kestrike::failover::zone_loop::config::TICK_US), lies inside
    /// the row's window. The run itself ticks every 50 ms, which `configure` sets. A run whose second tick fails to
    /// publish exits 4 and publishes no later status: its state directory keeps the first tick's sealed status byte
    /// for byte, which a reader that accepted the first tick refuses as a duplicate, so the zone reads no status from
    /// then on, the row's control. The row keeps one series a writer host and zone, so each status read here carries
    /// one zone part, of zone 1, the fixture configuration's zone. The test checks one status a tick, the default
    /// period and the kept seal; it runs no evaluator over them.
    #[test]
    fn a_run_that_ends_publishes_no_later_status_and_a_running_one_publishes_each_tick() {
        use kestrike::failover::report::ReportError;
        let catalog = "../kestrike/src/failover/report/alarms.json";
        let catalog = read_json(&Path::new(env!("CARGO_MANIFEST_DIR")).join(catalog));
        let rows = catalog["rows"].as_array().unwrap();
        let row = rows
            .iter()
            .find(|row| row["id"] == "status-absent")
            .unwrap();
        assert_eq!(
            (&row["signal"], &row["condition"]["op"]),
            (&json!("zones.tick"), &json!("absent"))
        );
        let window_us = row["window"]["us"].as_u64().unwrap();

        assert!(
            kestrike::failover::zone_loop::config::TICK_US < window_us,
            "the default tick lies inside the window"
        );

        let scratch = Scratch::new("absent-steady");
        let mut child = spawn(&scratch, "steady");
        await_pause(&scratch, &mut child);
        child.signal(libc::SIGTERM);
        assert_eq!(exit_code(&mut child), Some(0));
        let sealed = sealed_parts(&scratch, PAUSED_TICK);
        let ticks: Vec<(Zone, u64)> = sealed.iter().map(|part| (part.zone, part.tick)).collect();
        assert_eq!(
            ticks,
            [1, 2, 3].map(|tick| (Zone(1), tick)),
            "one sealed status a tick of zone 1"
        );

        let scratch = Scratch::new("absent-ended");
        let mut child = spawn(&scratch, "unpublished");
        assert_eq!(exit_code(&mut child), Some(4));
        assert_eq!(status_lines(&scratch).len(), 1);
        let first = fs::read(scratch.path().join("sealed-1")).unwrap();
        let kept = fs::read(scratch.path().join("state").join("status.sealed")).unwrap();
        assert_eq!(
            kept, first,
            "the state directory keeps the first tick's seal"
        );
        let key = StatusKey::derive(&[0x99; 32]);
        let mut reader = StatusReader::default();
        let mut accept = |bytes: &[u8]| {
            reader
                .accept(bytes, |host| (host.get() == 900).then_some(key))
                .map(|status| {
                    let [part] = &status.zones[..] else {
                        panic!("{status:?}");
                    };
                    (status.sequence, part.zone, part.tick)
                })
        };
        assert_eq!(accept(&first), Ok((1, Zone(1), 1)));
        assert_eq!(
            accept(&kept),
            Err(ReportError::Duplicate),
            "the kept file is no later status"
        );
    }

    #[test]
    fn a_stop_before_the_first_tick_exits_0_without_a_tick() {
        let scratch = Scratch::new("stopped");
        let mut child = spawn(&scratch, "stopped");
        assert_eq!(exit_code(&mut child), Some(0));
        let (exit, calls) = calls(&scratch);
        assert_eq!(exit, json!("Stopped"));
        assert_eq!(calls, ["DescribeTable"]);
        let stdout = fs::read_to_string(scratch.path().join("stdout")).unwrap();
        assert!(!stdout.contains("tick="), "{stdout}");
        assert!(
            !scratch.path().join("state").join("status.sealed").exists(),
            "the run sealed no status"
        );
        assert!(!stdout.contains("status_schema="), "{stdout}");
    }

    const DAY_US: u64 = 86_400_000_000;
    const UNSTAMPED: &str = "so this run's seals carry the wall clock's reading";
    const LIFTED: &str = "below the last seal stamp this state directory held at the start";

    fn stamped_run(
        scratch: &Scratch,
        ahead_us: u64,
        ahead_reads: usize,
    ) -> (String, Vec<(u64, Vec<u8>)>) {
        let log = scratch.path().join("stderr");
        let stderr = Stdio::from(fs::File::create(&log).unwrap());
        let mut command = child_command(scratch, "steady", stderr);
        command.env(AHEAD, ahead_us.to_string());
        command.env(AHEAD_READS, ahead_reads.to_string());
        let mut child = ServiceChild(command.spawn().unwrap());
        await_pause(scratch, &mut child);
        child.signal(libc::SIGTERM);
        let code = exit_code(&mut child);
        let log = fs::read_to_string(log).unwrap();
        assert_eq!(code, Some(0), "{log}");
        fs::remove_file(scratch.path().join("paused")).unwrap();
        let state = scratch.path().join("state");
        let ticks = (1..=PAUSED_TICK).map(|tick| {
            let (document, sealed) = match tick {
                PAUSED_TICK => (state.join("status.json"), state.join("status.sealed")),
                _ => (
                    scratch.path().join(format!("status-{tick}.json")),
                    scratch.path().join(format!("sealed-{tick}")),
                ),
            };
            let document = read_json(&document);
            assert_eq!(document["tick"], json!(tick), "{document}");
            let observed_at_us = document["observed_at_us"].as_u64().unwrap();
            (observed_at_us, fs::read(sealed).unwrap())
        });
        (log, ticks.collect())
    }

    #[test]
    fn a_verifier_accepts_the_runs_behind_a_clock_that_ran_a_day_ahead_and_was_set_right() {
        let scratch = Scratch::new("clock-ahead");
        let init = command("init", &configure(&scratch));
        assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
        let key = StatusKey::derive(&[0x99; 32]);
        let mut reader = StatusReader::default();
        let mut last_us = None;
        let mut logs = Vec::new();
        for run in 1..=8 {
            let began_us = wall_us();
            let ahead_us = if run <= 4 { DAY_US } else { 0 };
            let (log, ticks) = stamped_run(&scratch, ahead_us, PAUSED_TICK);
            let floor_us = last_us.map_or(0, |last_us: u64| last_us + 1);
            let mut stamped_us = floor_us;
            for (tick, (observed_at_us, sealed)) in ticks.iter().enumerate() {
                let status = reader.accept(sealed, |host| (host.get() == 900).then_some(key));
                let status = status
                    .unwrap_or_else(|refused| panic!("run {run}, tick {}: {refused:?}", tick + 1));
                stamped_us = stamped_us.max(*observed_at_us);
                assert_eq!(status.sealed_at_us, stamped_us, "run {run}: {log}");
                let read_us = (began_us + ahead_us).saturating_sub(WALL_STEP_US);
                assert!(*observed_at_us >= read_us, "run {run}: {observed_at_us}");
                assert!(*observed_at_us < wall_us() + ahead_us + WALL_STEP_US);
            }
            assert_eq!(stamped_us == floor_us, run > 4, "run {run}: {log}");
            logs.push((run, log, ticks[0].0, last_us, floor_us));
            last_us = Some(stamped_us);
        }
        for (run, log, read_us, last_us, floor_us) in logs {
            let lifted = run > 4;
            assert_eq!(log.matches(LIFTED).count(), usize::from(lifted), "{log}");
            assert_eq!(
                log.matches(UNSTAMPED).count(),
                usize::from(run == 1),
                "{log}"
            );
            if let Some(last_us) = last_us.filter(|_| lifted) {
                let line = format!(
                    "kestrike-reconciler: tick 1: the wall clock reads {read_us} us, {} us {LIFTED} ({last_us} us), \
                     so each seal carries {floor_us} us until the clock passes it\n",
                    last_us - read_us
                );
                assert!(log.contains(&line), "{line}: {log}");
            }
        }
    }

    #[test]
    fn a_run_over_no_sealed_status_or_a_damaged_one_seals_by_the_clock_and_says_so() {
        let scratch = Scratch::new("clock-unstamped");
        let init = command("init", &configure(&scratch));
        assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
        let key = StatusKey::derive(&[0x99; 32]);
        let (log, ahead) = stamped_run(&scratch, DAY_US, PAUSED_TICK);
        let absent = format!(
            "kestrike-reconciler: the state directory holds no status.sealed, {UNSTAMPED}\n"
        );
        assert_eq!(log.matches(UNSTAMPED).count(), 1, "{log}");
        assert!(log.contains(&absent), "{log}");
        let sealed = scratch.path().join("state").join("status.sealed");
        let mut bytes = fs::read(&sealed).unwrap();
        bytes[45] ^= 1;
        fs::write(&sealed, &bytes).unwrap();
        let (log, right) = stamped_run(&scratch, 0, PAUSED_TICK);
        let damaged = format!(
            "kestrike-reconciler: the state directory's status.sealed does not verify as a status of this run's \
             writer (Tag), {UNSTAMPED}\n"
        );
        assert_eq!(log.matches(UNSTAMPED).count(), 1, "{log}");
        assert!(log.contains(&damaged), "{log}");
        assert_eq!(log.matches(LIFTED).count(), 0, "{log}");
        let mut reader = StatusReader::default();
        let mut stamped_us = 0;
        for (observed_at_us, sealed) in &right {
            let status = reader.accept(sealed, |host| (host.get() == 900).then_some(key));
            stamped_us = stamped_us.max(*observed_at_us);
            assert_eq!(status.unwrap().sealed_at_us, stamped_us, "{log}");
        }
        assert!(
            stamped_us < ahead[0].0,
            "{stamped_us} against {}",
            ahead[0].0
        );
    }

    #[test]
    fn a_clock_set_back_below_the_floor_behind_a_higher_seal_of_the_run_prints_no_line_on_a_raised_seal()
     {
        let scratch = Scratch::new("clock-set-back");
        let init = command("init", &configure(&scratch));
        assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
        let key = StatusKey::derive(&[0x99; 32]);
        let mut reader = StatusReader::default();
        let mut accept = |sealed: &[u8]| {
            let status = reader.accept(sealed, |host| (host.get() == 900).then_some(key));
            status.unwrap().sealed_at_us
        };
        let (_, earlier) = stamped_run(&scratch, DAY_US, PAUSED_TICK);
        let last_us = earlier.iter().map(|(_, sealed)| accept(sealed)).max();
        let last_us = last_us.unwrap();
        let (log, ticks) = stamped_run(&scratch, 2 * DAY_US, 1);
        let (ahead_us, _) = ticks[0];
        assert!(ahead_us > last_us, "{ahead_us} against {last_us}");
        for (tick, (observed_at_us, sealed)) in ticks.iter().enumerate() {
            assert_eq!(*observed_at_us <= last_us, tick > 0, "tick {}", tick + 1);
            assert_eq!(accept(sealed), ahead_us, "tick {}: {log}", tick + 1);
        }
        assert_eq!(log.matches(LIFTED).count(), 0, "{log}");
        assert_eq!(log.matches(UNSTAMPED).count(), 0, "{log}");
    }
}

/// `verdict` as the binary runs it behind its volume listing, over a listing each case injects in the child process.
mod verdicts {
    use super::*;

    fn listed(id: &str, state: ListedVolumeState, status: VolumeStatus) -> ListedVolume {
        ListedVolume {
            volume: VolumeId::new(id).unwrap(),
            condition: VolumeCondition { state, status },
            attachments: Vec::new(),
            units: 64,
            layout: None,
        }
    }

    /// The volume listing `name` stands for, one answer for both describe actions. `between` names `vol-0a` in two
    /// forms, by its capacity, with the row of `vol-0b` between the pair; `one-form` is that listing with the pair
    /// in one form.
    fn listing(name: &str) -> Result<Vec<ListedVolume>, Unlisted> {
        let in_use = |id| listed(id, ListedVolumeState::InUse, VolumeStatus::Ok);
        match name {
            "complete" => {
                let attached = |order: [&str; 2]| ListedVolume {
                    attachments: order.map(str::to_owned).to_vec(),
                    ..listed("vol-0b", ListedVolumeState::InUse, VolumeStatus::Warning)
                };
                Ok(vec![
                    listed("vol-0d", ListedVolumeState::Error, VolumeStatus::Ok),
                    attached(["i-0000000000000000b", "i-0000000000000000c"]),
                    listed(
                        "vol-f",
                        ListedVolumeState::Available,
                        VolumeStatus::InsufficientData,
                    ),
                    in_use("vol-0a"),
                    attached(["i-0000000000000000c", "i-0000000000000000b"]),
                ])
            }
            "failed" => Err(Unlisted),
            "between" => {
                let other = ListedVolume {
                    units: 65,
                    ..in_use("vol-0a")
                };
                Ok(vec![in_use("vol-0a"), in_use("vol-0b"), other])
            }
            "one-form" => Ok(vec![in_use("vol-0a"), in_use("vol-0b"), in_use("vol-0a")]),
            other => panic!("unknown listing {other}"),
        }
    }

    /// A volume source that gives the listing [`LISTING`] names and counts its calls by zone. A second call fails
    /// the child at once, so a run that reads its source again ends with libtest's status and not in a loop.
    struct Injected {
        answer: Result<Vec<ListedVolume>, Unlisted>,
        calls: Vec<Zone>,
        /// The sightings of the call, until `sighted` takes them.
        sighted: Vec<(VolumeId, Vec<String>)>,
    }

    /// The source of the listing `name`, not yet called.
    fn injected(name: &str) -> Injected {
        Injected {
            answer: listing(name),
            calls: Vec::new(),
            sighted: Vec::new(),
        }
    }

    impl VolumeSource for Injected {
        /// A failed listing leaves one sighting, as the service's listing leaves the sightings of the rows it
        /// read ahead of its refusal. The command prints no line of it.
        fn volumes(&mut self, zone: Zone) -> Result<Vec<ListedVolume>, Unlisted> {
            assert!(self.calls.is_empty(), "a second call of the volume source");
            self.calls.push(zone);
            if self.answer.is_err() {
                let instance = "i-0000000000000000b".to_owned();
                self.sighted = vec![(VolumeId::new("vol-0a").unwrap(), vec![instance])];
            }
            self.answer.clone()
        }

        /// Takes the sightings, as the service's listing does, so a second call returns none.
        fn sighted(&mut self) -> Vec<(VolumeId, Vec<String>)> {
            std::mem::take(&mut self.sighted)
        }
    }

    /// The injected source hands a failed listing's sighting out once, as the service's listing does
    /// (`VolumeSource::sighted`): the first take behind the failed call returns the one sighting and a second
    /// take returns none. A source that was not called holds none, and a whole listing leaves none.
    #[test]
    fn the_injected_source_hands_a_failed_listing_s_sighting_out_once() {
        let mut failed = injected("failed");
        assert!(failed.sighted().is_empty());
        assert_eq!(failed.volumes(Zone(1)), Err(Unlisted));
        let instance = "i-0000000000000000b".to_owned();
        let sighting = (VolumeId::new("vol-0a").unwrap(), vec![instance]);
        assert_eq!(failed.sighted(), [sighting]);
        assert!(failed.sighted().is_empty());
        let mut whole = injected("one-form");
        assert_eq!(whole.volumes(Zone(1)), listing("one-form"));
        assert!(whole.sighted().is_empty());
    }

    /// The first failure a failed listing names.
    const REFUSED: &str = "DescribeVolumes answered HTTP 403 with the code UnauthorizedOperation";

    /// A failed listing names [`REFUSED`] behind its call, as the service's listing names the first failure of a
    /// read that returned `Unlisted`; a source that was not called names none, and a listing that returned its
    /// rows names none.
    impl Refused for Injected {
        fn refused(&self) -> Option<String> {
            let failed = !self.calls.is_empty() && self.answer.is_err();
            failed.then(|| REFUSED.to_owned())
        }
    }

    /// The line the child writes on standard output ahead of the command's own output.
    const STARTED: &str = "verdicts::child runs the command";

    const REFUSING: &str = "KESTRIKE_RECONCILER_REFUSING";

    /// The child process: loads the configuration in the scratch directory [`CHILD`] names, writes [`STARTED`],
    /// runs `process::verdict` over the listing [`LISTING`] names, and exits with its code. A run that did not
    /// call its source once, for the configured zone, fails this case, so the child then exits with libtest's
    /// status and no code of the command. It runs only where a case started it ([`child_of`]); in any other run
    /// of the suite it returns at once.
    #[test]
    fn child() {
        let Some(scratch) = child_of("verdicts::child") else {
            return;
        };
        let name = std::env::var(LISTING).unwrap();
        let service = config::load(&scratch.join("config.json")).unwrap();
        let mut volumes = injected(&name);
        println!("{STARTED}");
        if let Ok(named) = std::env::var(REFUSING) {
            use std::os::fd::AsRawFd;
            let streams = refusing().into_iter();
            let (_, stream, _) = { streams }.find(|(name, ..)| *name == named).unwrap();
            // SAFETY: `stream` and descriptor 1 are open descriptors of this process.
            assert_eq!(unsafe { libc::dup2(stream.as_raw_fd(), 1) }, 1);
        }
        let code = process::verdict(service.bounds(), &mut volumes);
        assert_eq!(volumes.calls, [service.bounds().config().zone]);
        std::process::exit(i32::from(code));
    }

    /// One entry of the scratch directory: its name, its device, inode and mode, its modification time and its
    /// bytes.
    type Entry = (String, [u64; 3], SystemTime, Vec<u8>);

    /// What the scratch directory holds: each entry's name, device, inode, mode, modification time and bytes,
    /// and the directory's own modification time. Every entry is a regular file.
    fn held(scratch: &Scratch) -> (Vec<Entry>, SystemTime) {
        let mut files: Vec<Entry> = fs::read_dir(scratch.path())
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let name = entry.file_name().into_string().unwrap();
                let meta = fs::symlink_metadata(entry.path()).unwrap();
                assert!(meta.is_file(), "{name} is no regular file");
                let identity = [meta.dev(), meta.ino(), u64::from(meta.mode())];
                let bytes = fs::read(entry.path()).unwrap();
                (name, identity, meta.modified().unwrap(), bytes)
            })
            .collect();
        files.sort();
        let touched = fs::metadata(scratch.path()).unwrap().modified().unwrap();
        (files, touched)
    }

    /// One run of the child over the configuration in `scratch` and the listing `name`: what the command wrote
    /// on standard output, what the process wrote on standard error, and its exit code. The child is this
    /// process's own image. The command's standard output is what follows the line [`STARTED`], and the child
    /// exits before libtest writes more.
    ///
    /// No write: ahead of the run the helper sets each scratch file's modification time, and then the scratch
    /// directory's, to a fixed past value, and behind the run it holds the directory to what it held: the same
    /// entries with their identity, mode, time and bytes, and the directory's own time, which an entry made and
    /// removed inside the run would move.
    fn run(scratch: &Scratch, name: &str) -> (String, String, Option<i32>) {
        run_over(scratch, name, None)
    }

    fn run_over(
        scratch: &Scratch,
        name: &str,
        refusing: Option<&str>,
    ) -> (String, String, Option<i32>) {
        let past = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        for entry in fs::read_dir(scratch.path()).unwrap() {
            let file = fs::File::open(entry.unwrap().path()).unwrap();
            file.set_modified(past).unwrap();
        }
        let directory = fs::File::open(scratch.path()).unwrap();
        directory.set_modified(past).unwrap();
        let before = held(scratch);
        assert_eq!(before.1, past);
        let output = Command::new("/proc/self/exe")
            .args([
                "verdicts::child",
                "--exact",
                "--nocapture",
                "--test-threads",
                "1",
            ])
            .env(CHILD, scratch.path())
            .env(LISTING, name)
            .envs(refusing.map(|stream| (REFUSING, stream)))
            .output()
            .unwrap();
        assert!(
            held(scratch) == before,
            "{name}: the run changed the scratch directory"
        );
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let (_, written) = stdout
            .split_once(&format!("{STARTED}\n"))
            .unwrap_or_else(|| panic!("the child ran no command: {stdout}"));
        (written.to_owned(), stderr(&output), output.status.code())
    }

    /// The names the scratch directory holds, sorted.
    fn entries(scratch: &Scratch) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(scratch.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// A complete read through the command's composition: the first line and one line for each listed volume, in
    /// the order of the volume IDs, reach standard output and nothing reaches standard error; the process exits
    /// 0; and the scratch directory holds the three fixture files and no `state` entry behind the run, as before
    /// it. The process reads its own boot clock, so the run also shows that clock read.
    #[test]
    fn a_complete_read_prints_its_lines_on_standard_output_alone_exits_0_and_leaves_no_entry() {
        let scratch = Scratch::new("verdict-child-complete");
        scratch.config(|_| {});
        let files = ["config.json", "directory.json", "status.key"];
        assert_eq!(entries(&scratch), files);
        let (written, errors, code) = run(&scratch, "complete");
        let lines = [
            "kestrike-reconciler: verdict zone=1 name=zz-fixture-1a volumes=complete observations=1 loss_run=2 listed=4\n",
            "volume=vol-f state=Available status=InsufficientData verdict=none\n",
            "volume=vol-0a state=InUse status=Ok verdict=Available\n",
            "volume=vol-0b state=InUse status=Warning verdict=Impaired\n",
            "volume=vol-0d state=Error status=Ok verdict=Impaired\n",
        ];
        assert_eq!(written, lines.concat());
        assert_eq!(errors, "");
        assert_eq!(code, Some(0));
        assert_eq!(entries(&scratch), files);
    }

    #[test]
    fn a_run_whose_lines_standard_output_refuses_exits_1_behind_a_complete_read_and_5_behind_an_incomplete_one()
     {
        let scratch = Scratch::new("verdict-child-refused");
        scratch.config(|_| {});
        for (name, _, error) in refusing() {
            let named = format!("kestrike-reconciler: standard output: {error}\n");
            let complete = run_over(&scratch, "complete", Some(name));
            assert_eq!(complete, (String::new(), named.clone(), Some(1)), "{name}");
            let failed = run_over(&scratch, "failed", Some(name));
            let listing = format!("kestrike-reconciler: the volume listing: {REFUSED}\n");
            assert_eq!(failed, (String::new(), named + &listing, Some(5)), "{name}");
        }
    }

    /// An incomplete read prints the configured zone and loss run as a complete one does: in zone 7 with
    /// `loss_ticks` 3, a failed listing prints `zone=7`, `volumes=incomplete` and `loss_run=3` and no volume line,
    /// the process exits 5, and standard error holds one line, the first failure the listing names.
    #[test]
    fn an_incomplete_read_in_another_zone_with_another_loss_run_names_both_and_exits_5() {
        let scratch = Scratch::new("verdict-child-failed");
        scratch.config(|config| {
            config["zone"] = json!(7);
            config["loss_ticks"] = json!(3);
        });
        scratch.directory(|directory| {
            directory["zone"] = json!(7);
            for host in directory["hosts"].as_array_mut().unwrap() {
                host["zone"] = json!(7);
            }
        });
        let (written, errors, code) = run(&scratch, "failed");
        assert_eq!(
            written,
            "kestrike-reconciler: verdict zone=7 name=zz-fixture-1a volumes=incomplete observations=1 loss_run=3\n"
        );
        assert_eq!(
            errors,
            format!("kestrike-reconciler: the volume listing: {REFUSED}\n")
        );
        assert_eq!(code, Some(5));
    }

    /// Two rows that name one volume in two forms leave the read incomplete where a third volume's row stands
    /// between them. The loop's own volume read refuses the listing the command takes and takes the same listing
    /// with the pair in one form, and the command prints the first incomplete with exit 5 and the second complete
    /// with its two volumes and exit 0. The listing returned its rows and names no failure, so the incomplete run
    /// prints nothing on standard error.
    #[test]
    fn a_volume_between_two_rows_that_name_one_volume_in_two_forms_leaves_the_read_incomplete() {
        let scratch = Scratch::new("verdict-child-between");
        let service = config::load(&scratch.config(|_| {})).unwrap();
        let read = |name: &str| {
            let mut memory = VolumeMemory::new(service.bounds());
            volume_read(&mut memory, listing(name), 1, 0)
        };
        assert_eq!(read("between"), Err(Unlisted));
        assert_eq!(read("one-form"), listing("one-form"));
        let (written, errors, code) = run(&scratch, "between");
        assert_eq!(
            written,
            "kestrike-reconciler: verdict zone=1 name=zz-fixture-1a volumes=incomplete observations=1 loss_run=2\n"
        );
        assert_eq!(errors, "");
        assert_eq!(code, Some(5));
        let (written, errors, code) = run(&scratch, "one-form");
        let lines = [
            "kestrike-reconciler: verdict zone=1 name=zz-fixture-1a volumes=complete observations=1 loss_run=2 listed=2\n",
            "volume=vol-0a state=InUse status=Ok verdict=Available\n",
            "volume=vol-0b state=InUse status=Ok verdict=Available\n",
        ];
        assert_eq!(written, lines.concat());
        assert_eq!(errors, "");
        assert_eq!(code, Some(0));
    }
}

/// When `/dev/full` rejects a diagnostic, the command retains its chosen exit code. When `/dev/full` rejects
/// the `init` report, `init` exits with code 1.
#[test]
fn exit_codes_stand_when_standard_output_and_error_refuse_writes() {
    let scratch = Scratch::new("full");
    let config = scratch.config(|_| {});
    let run = |name: &str| {
        Command::new(env!("CARGO_BIN_EXE_kestrike-reconciler"))
            .args([name.as_ref(), "--config".as_ref(), config.as_os_str()])
            .stdout(full())
            .stderr(full())
            .status()
            .unwrap()
            .code()
    };
    assert_eq!(run("init"), Some(1));
    assert!(scratch.path().join("state").join("watermark").exists());
    assert_eq!(run("init"), Some(4));
    assert_eq!(run("actuate"), Some(2));
}

mod long_ticks {
    use std::cell::Cell;

    use kestrike::failover::records::{CreationSource, Layout, Lineage, VolumeRecord, VolumeState};
    use kestrike::failover::zone_loop::evidence::{
        ListedVolumeState, VolumeCondition, VolumeStatus,
    };

    use super::*;

    const READ_US: u64 = 400_000;
    const TICK_US: u64 = 1_000_000;
    /// A zone listing's deadline, from the client's own table.
    const DEADLINE_US: u64 = 10_000_000;
    const SHAPE: &str = "KESTRIKE_RECONCILER_SHAPE";
    /// The child raises SIGTERM during volume listing on this tick.
    const LAST_TICK: usize = 4;

    /// What the child's loop clock counts: `read_us` a store read, `publish_us` a publish, `line_us` each line
    /// on a slow publish, `pause_us` once at the third store read, and the first `fails` reads of shard 2's
    /// record, each of which fails at `DEADLINE_US`.
    #[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
    struct Shape {
        read_us: u64,
        publish_us: u64,
        print_us: u64,
        line_us: u64,
        pause_us: u64,
        instances_us: u64,
        instance_wait_us: u64,
        listing_us: u64,
        wait_us: u64,
        raise_us: u64,
        fails: u8,
        unread: bool,
        idle_us: u64,
        quick: u8,
        /// `lost_us` sets the total duration of a failed read, including `read_us`; 0 selects `DEADLINE_US`.
        lost_us: u64,
        grouped: bool,
    }

    pub(super) fn volume_record(volume: &str, shard: u32) -> VolumeRecord {
        VolumeRecord {
            volume: VolumeId::new(volume).unwrap(),
            state: VolumeState::Provisioning,
            source: CreationSource::Provisioned,
            lineage: Lineage::None,
            modification: None,
            layout: Layout {
                units: 64,
                slots: 3,
                slot_units: 3,
                entries: 64,
            },
            next: 0,
            forced: false,
            fence: 0,
            pairs: Vec::new(),
            events: Vec::new(),
            shard: Some(Shard::new(shard).unwrap()),
        }
    }

    struct Slow {
        reads: Rc<Cell<u64>>,
        /// Loop-clock time beside the reads' own.
        extra: Rc<Cell<u64>>,
        shape: Shape,
        items: BTreeMap<String, Item>,
        idle: Rc<Cell<u8>>,
    }

    impl Exchange for Slow {
        fn get(&mut self, key: &str) -> Result<Option<Item>, Fault> {
            self.reads.set(self.reads.get() + 1);
            if self.reads.get() == 3 {
                self.extra.set(self.extra.get() + self.shape.pause_us);
            }
            if self.reads.get() == 1 && self.shape.idle_us > 0 {
                self.idle.set(1);
            }
            if self.shape.quick > 0 && key == "replacement#3" {
                self.shape.quick -= 1;
                return Err(Fault::Transport);
            }
            if self.shape.fails > 0 && key == "shard#2" {
                self.shape.fails -= 1;
                let lost_us = match self.shape.lost_us {
                    0 => DEADLINE_US,
                    lost_us => lost_us,
                };
                let waited = lost_us - self.shape.read_us;
                self.extra.set(self.extra.get() + waited);
                return Err(Fault::Transport);
            }
            Ok(self.items.get(key).cloned())
        }

        fn get_all(&mut self, keys: &[String]) -> Vec<Result<Option<Item>, Fault>> {
            if !self.shape.grouped {
                return keys.iter().map(|key| self.get(key)).collect();
            }
            self.reads.set(self.reads.get() + 1);
            let held = |key: &String| Ok(self.items.get(key).cloned());
            keys.iter().map(held).collect()
        }

        fn at_once(&self) -> usize {
            64
        }

        fn write(&mut self, _: &str, _: &Write) -> Result<Version, Fault> {
            Err(Fault::Transport)
        }

        fn namespace(&self) -> Namespace {
            NAMESPACE
        }

        fn request_us(&self) -> Option<u64> {
            None
        }
    }

    struct Erring {
        scratch: PathBuf,
        listings: usize,
        extra: Rc<Cell<u64>>,
        shape: Shape,
    }

    struct Listed {
        listings: usize,
        extra: Rc<Cell<u64>>,
        shape: Shape,
    }

    impl Refused for Listed {
        fn refused(&self) -> Option<String> {
            None
        }
    }

    impl InstanceSource for Listed {
        fn instances(&mut self, _: Zone) -> Result<Vec<Instance>, Unlisted> {
            self.listings += 1;
            let wait_us = match self.listings {
                2 => self.shape.instance_wait_us,
                _ => 0,
            };
            (self.extra).set(self.extra.get() + self.shape.instances_us + wait_us);
            Ok(Vec::new())
        }
    }

    impl Refused for Erring {
        fn refused(&self) -> Option<String> {
            None
        }
    }

    impl VolumeSource for Erring {
        fn volumes(&mut self, _: Zone) -> Result<Vec<ListedVolume>, Unlisted> {
            self.listings += 1;
            let wait_us = if self.listings == 2 {
                self.shape.wait_us
            } else {
                0
            };
            (self.extra).set(self.extra.get() + self.shape.listing_us + wait_us);
            if self.listings > 1 {
                let published = self.scratch.join("state").join("status.json");
                let kept = format!("status-{}.json", self.listings - 1);
                fs::copy(published, self.scratch.join(kept)).unwrap();
            }
            if self.listings == LAST_TICK {
                // SAFETY: `serve` installed the stop handler for SIGTERM before the loop's first tick.
                assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
            }
            let listed = |volume: &str, state, status, attachments: &[&str]| ListedVolume {
                volume: VolumeId::new(volume).unwrap(),
                condition: VolumeCondition { state, status },
                attachments: attachments.iter().map(|id| (*id).to_owned()).collect(),
                units: 64,
                layout: None,
            };
            let (error, in_use) = (ListedVolumeState::Error, ListedVolumeState::InUse);
            Ok(vec![
                listed("vol-0a", error, VolumeStatus::Impaired, &[]),
                listed("vol-0b", in_use, VolumeStatus::Ok, &["i-0000000000000000c"]),
            ])
        }
    }

    #[test]
    fn child() {
        let Some(scratch) = child_of("long_ticks::child") else {
            return;
        };
        let service = config::load(&scratch.join("config.json")).unwrap();
        let shape: Shape = serde_json::from_str(&std::env::var(SHAPE).unwrap()).unwrap();
        let item = |value: Vec<u8>| Item {
            version: Version::FIRST,
            value,
        };
        let directory = read_json(&scratch.join("directory.json"));
        let mut items = BTreeMap::new();
        for listed in directory["shards"].as_array().unwrap() {
            let shard = u32::try_from(listed["shard"].as_u64().unwrap()).unwrap();
            let volume = format!("vol-{:02x}", shard + 9);
            let record = ShardRecord {
                shard: Shard::new(shard).unwrap(),
                active: VolumeId::new(&volume).unwrap(),
                owner: Host::new(10 + u64::from(shard.min(2))).unwrap(),
                ..shard_record()
            };
            items.insert(format!("shard#{shard}"), item(record.encode()));
            let record = volume_record(&volume, shard);
            items.insert(format!("volume#{volume}"), item(record.encode()));
        }
        let (reads, extra) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let idle = Rc::new(Cell::new(0));
        let table = Slow {
            reads: reads.clone(),
            extra: extra.clone(),
            shape,
            items,
            idle: idle.clone(),
        };
        let volumes = Erring {
            scratch: scratch.clone(),
            listings: 0,
            extra: extra.clone(),
            shape,
        };
        let instances = Listed {
            listings: 0,
            extra: extra.clone(),
            shape,
        };
        let published = || {
            let document = fs::read(scratch.join("state").join("status.json")).ok()?;
            serde_json::from_slice::<Value>(&document).ok()?["tick"].as_u64()
        };
        let lines = || {
            let log = fs::read_to_string(scratch.join("stderr")).unwrap();
            log.matches("published and printed").count() as u64
        };
        let printed = || {
            let log = fs::read_to_string(scratch.join("stdout")).unwrap();
            log.lines().filter(|line| line.starts_with("tick=")).count() as u64
        };
        let tripped = Cell::new(false);
        let watermark = scratch.join("state").join("watermark");
        let written = RefCell::new(fs::read(&watermark).unwrap());
        let clock = || {
            if shape.unread && reads.get() == 3 && !tripped.replace(true) {
                return Err(std::io::Error::other("no reading"));
            }
            let mut raised = false;
            if shape.raise_us > 0 || shape.idle_us > 0 {
                let bytes = fs::read(&watermark).unwrap();
                if *written.borrow() != bytes {
                    extra.set(extra.get() + shape.raise_us);
                    written.replace(bytes);
                    raised = true;
                }
            }
            match idle.get() {
                1 => idle.set(2),
                2 if !raised => {
                    extra.set(extra.get() + shape.idle_us);
                    idle.set(3);
                }
                _ => {}
            }
            let mut now = reads.get() * shape.read_us + extra.get();
            if shape.publish_us > 0 {
                now += published().unwrap_or(0) * shape.publish_us + lines() * shape.line_us;
            }
            if shape.print_us > 0 {
                now += printed() * shape.print_us;
            }
            Ok(now)
        };
        let none = || None::<CallFaults>;
        let exit = run::serve(
            &service,
            || Ok((table, none)),
            instances,
            volumes,
            clock,
            run::wall_us,
        );
        std::process::exit(i32::from(exit.code()));
    }

    /// Runs the child over `shards` shards under `shape` and returns its exit code, its standard error and
    /// each tick's `status.json`.
    fn published(
        name: &str,
        shards: u32,
        tick_us: u64,
        shape: Shape,
    ) -> (Option<i32>, String, Vec<Value>) {
        let scratch = Scratch::new(name);
        let config = scratch.config(|config| config["tick_us"] = json!(tick_us));
        let layout = json!({ "units": 64, "slots": 3, "slot_units": 3, "entries": 64 });
        scratch.directory(|directory| {
            let listed = (1..=shards).map(|shard| json!({ "shard": shard, "layout": layout }));
            directory["shards"] = listed.collect();
        });
        let init = command("init", &config);
        assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
        let stderr = fs::File::create(scratch.path().join("stderr")).unwrap();
        let stdout = fs::File::create(scratch.path().join("stdout")).unwrap();
        let mut command = Command::new("/proc/self/exe");
        command
            .args([
                "long_ticks::child",
                "--exact",
                "--nocapture",
                "--test-threads",
                "1",
            ])
            .env(CHILD, scratch.path())
            .env(SHAPE, serde_json::to_string(&shape).unwrap())
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr));
        let mut child = ServiceChild(command.spawn().unwrap());
        let code = exit_code(&mut child);
        let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
        let documents = (1..=LAST_TICK).map(|tick| {
            let document = match tick {
                LAST_TICK => read_json(&scratch.path().join("state").join("status.json")),
                _ => read_json(&scratch.path().join(format!("status-{tick}.json"))),
            };
            assert_eq!(document["tick"], json!(tick), "{name}: {document}");
            assert_eq!(document["complete"]["volumes"], json!(true), "{name}");
            document
        });
        (code, log, documents.collect())
    }

    fn documents(
        name: &str,
        shards: u32,
        tick_us: u64,
        shape: Shape,
    ) -> (Option<i32>, String, Vec<Value>) {
        let (code, log, documents) = published(name, shards, tick_us, shape);
        for document in &documents {
            assert_eq!(document["overran"], json!(true), "{name}: {document}");
        }
        (code, log, documents)
    }

    fn state(document: &Value) -> Value {
        let rows = document["shards"].as_array().unwrap();
        let first = rows.iter().find(|row| row["shard"] == json!(1)).unwrap();
        first["state"].clone()
    }

    /// `run` returns the child's exit code, standard error, and shard 1's state for each tick.
    fn run(
        name: &str,
        shards: u32,
        tick_us: u64,
        shape: Shape,
    ) -> (Option<i32>, String, Vec<Value>) {
        let (code, log, documents) = documents(name, shards, tick_us, shape);
        (code, log, documents.iter().map(state).collect())
    }

    const CONTINUED: [&str; LAST_TICK] = ["VolumeImpaired", "Replacing", "Replacing", "Replacing"];
    const RESTARTED: [&str; LAST_TICK] =
        ["VolumeImpaired", "VolumeImpaired", "Replacing", "Replacing"];
    /// The state of a shard whose volume reads lost on a tick that leaves the loss undecided.
    const UNDECIDED: &str = "LossUnconfirmed";
    const STILL: &str = "us, longer than two reads' deadlines and one tick period (21000000 us), so its \
                         listings count from its start";

    #[test]
    fn ticks_longer_than_two_tick_periods_read_an_error_volume_lost_on_its_second_listing() {
        let base = Shape {
            read_us: READ_US,
            ..Shape::default()
        };
        let (publish_us, line_us) = (1_500_000, 1_500_000);
        let shapes = [
            ("long-ticks", base),
            ("long-ticks-publish", Shape { publish_us, ..base }),
            (
                "long-ticks-line",
                Shape {
                    publish_us,
                    line_us,
                    ..base
                },
            ),
        ];
        for (name, shape) in shapes {
            let (code, log, documents) = documents(name, 2, TICK_US, shape);
            assert_eq!(code, Some(0), "{name}: {log}");
            let states: Vec<Value> = documents.iter().map(state).collect();
            assert_eq!(states, CONTINUED, "{name}: {log}");
            let seven = "the census and three reads a shard";
            for document in &documents {
                let took = |field: &str| document[field].as_u64().unwrap();
                let length_us = took("ended_us") - took("observed_us");
                assert_eq!(length_us, 7 * READ_US, "{name}, {seven}: {document}");
                assert_eq!(
                    document["part"]["surveys_late"], document["tick"],
                    "{name}, a survey of 2.8 s on each tick of 1 s: {document}"
                );
                let store = &document["complete"]["store"];
                assert_eq!(store, &json!(true), "{name}: {document}");
            }
            for tick in 1..=LAST_TICK {
                let overrun =
                    format!("tick {tick} took 2800000 us, longer than tick_us (1000000 us)");
                assert!(log.contains(&overrun), "{name}, {seven}: {log}");
            }
            assert!(!log.contains("tick started"), "{name}: {log}");
            assert!(!log.contains("made no progress"), "{name}: {log}");
            let slow = "published and printed its status for 1500000 us, longer than tick_us";
            let printed = log.matches(slow).count();
            let expected = if shape.publish_us > 0 { LAST_TICK } else { 0 };
            assert_eq!(printed, expected, "{name}: {log}");
        }
    }

    #[test]
    fn the_part_counts_the_one_tick_whose_survey_outlasts_its_period_and_no_tick_that_a_slow_publish_follows()
     {
        let slow_publish = Shape {
            read_us: 100_000,
            publish_us: 1_500_000,
            ..Shape::default()
        };
        let one_wait = Shape {
            wait_us: TICK_US,
            ..slow_publish
        };
        for (name, shape, late) in [
            ("survey-in-time", slow_publish, [0, 0, 0, 0]),
            ("survey-late-once", one_wait, [0, 1, 0, 0]),
        ] {
            let (code, log, documents) = published(name, 2, TICK_US, shape);
            assert_eq!(code, Some(0), "{name}: {log}");
            let counted: Vec<&Value> = (documents.iter())
                .map(|document| &document["part"]["surveys_late"])
                .collect();
            assert_eq!(counted, late.map(Value::from).each_ref(), "{name}: {log}");
            let overran: Vec<&Value> = documents.iter().map(|d| &d["overran"]).collect();
            let expected = late.map(|count| json!(count > 0));
            assert_eq!(overran, expected.each_ref(), "{name}: {log}");
        }
    }

    #[test]
    fn a_tick_of_3_001_reads_of_7_ms_continues_the_error_run() {
        let shape = Shape {
            read_us: 7_000,
            ..Shape::default()
        };
        let (code, log, states) = run("long-ticks-thousand", 1_000, TICK_US, shape);
        assert_eq!(code, Some(0), "{log}");
        let lost = ["VolumeImpaired", UNDECIDED, UNDECIDED, UNDECIDED];
        assert_eq!(states, lost, "{log}");
        for tick in 1..=LAST_TICK {
            let overrun = format!("tick {tick} took 21007000 us, longer than tick_us (1000000 us)");
            assert!(log.contains(&overrun), "{log}");
        }
        assert!(!log.contains("tick started"), "{log}");
        assert!(!log.contains("made no progress"), "{log}");
    }

    #[test]
    fn a_tick_over_1_000_shards_sends_its_3_001_reads_in_190_calls() {
        let shape = Shape {
            read_us: 7_000,
            grouped: true,
            ..Shape::default()
        };
        let (code, log, _) = run("long-ticks-groups", 1_000, TICK_US, shape);
        assert_eq!(code, Some(0), "{log}");
        for tick in 1..=LAST_TICK {
            let raises = if tick == 1 { 63 } else { 0 };
            let overrun = format!(
                "tick {tick} took 1330000 us, longer than tick_us (1000000 us): instances 0 us, volumes 0 us, \
                 store 1330000 us in 3001 reads, watermark 0 us in {raises} raises, store calls: 190\n"
            );
            assert!(
                log.contains(&overrun),
                "one call for the census and three for each of 63 groups of sixteen shards, 7 ms each, under \
                 an exchange that admits 64 reads at once: {log}"
            );
        }
    }

    #[test]
    fn a_tick_that_stood_still_between_two_reads_restarts_the_error_run() {
        let base = Shape {
            read_us: READ_US,
            ..Shape::default()
        };
        let bound_us = 2 * DEADLINE_US + TICK_US - 2 * READ_US;
        let stood = |pause_us| Shape { pause_us, ..base };
        let lost = |fails| Shape { fails, ..base };
        let failed = ["VolumeImpaired", UNDECIDED, "Replacing", "Replacing"];
        let shapes = [
            ("still-hour", stood(3_600_000_000), Err(3_600_800_000_u64)),
            ("still-past", stood(bound_us + 1), Err(21_000_001)),
            ("still-bound", stood(bound_us), Ok(CONTINUED)),
            ("still-deadline", lost(2), Ok(failed)),
            ("still-deadline-once", lost(1), Ok(CONTINUED)),
        ];
        for (name, shape, read) in shapes {
            let (code, log, states) = run(name, 2, TICK_US, shape);
            assert_eq!(code, Some(0), "{name}: {log}");
            let still_us = match read {
                Err(still_us) => still_us,
                Ok(continued) => {
                    assert_eq!(states, continued, "{name}: {log}");
                    assert!(!log.contains("made no progress"), "{name}: {log}");
                    assert!(!log.contains("tick started"), "{name}: {log}");
                    let seconds = log.matches("second sends").count();
                    let (sends, raises, failures) = match shape.fails {
                        0 => {
                            assert_eq!(seconds, 0, "{name}: {log}");
                            continue;
                        }
                        1 => (8, 1, ""),
                        _ => (6, 1, "; 2 reads of this source failed in the tick"),
                    };
                    let took = sends * READ_US + u64::from(shape.fails) * (DEADLINE_US - READ_US);
                    let overrun = format!(
                        "tick 1 took {took} us, longer than tick_us ({TICK_US} us): instances 0 us, volumes 0 us, \
                         store {took} us in {sends} reads, watermark 0 us in {raises} raises, second sends: 1, \
                         store calls: 5\n"
                    );
                    assert!(log.contains(&overrun), "{name}: {log}");
                    assert_eq!(seconds, 1, "{name}: {log}");
                    let fault =
                        format!("tick 1: store: GetItem of shard#2 returned Transport{failures}\n");
                    assert!(log.contains(&fault), "{name}: {log}");
                    continue;
                }
            };
            assert_eq!(states, RESTARTED, "{name}: {log}");
            let line = format!("tick 1 made no progress for {still_us} {STILL}");
            assert_eq!(log.matches("made no progress").count(), 1, "{name}: {log}");
            assert!(log.contains(&line), "{name}: {log}");
            let started_us = 7 * READ_US + shape.pause_us;
            let gap = format!("tick started {started_us} us after the previous one");
            assert_eq!(log.matches("tick started").count(), 1, "{name}: {log}");
            assert!(log.contains(&gap), "{name}: {log}");
        }
    }

    #[test]
    fn a_standstill_ahead_of_a_read_lost_twice_is_no_time_of_its_sends() {
        let shape = Shape {
            read_us: READ_US,
            listing_us: 11_000_000,
            fails: 2,
            idle_us: 4_000_000,
            quick: 1,
            lost_us: 1_000_000,
            ..Shape::default()
        };
        let (code, log, _) = run("idle-ahead-of-two-lost-sends", 3, 10_000_000, shape);
        assert_eq!(code, Some(0), "{log}");
        let first = log.lines().find(|line| line.contains("tick 1 took "));
        let first = first.unwrap_or_else(|| panic!("no line of tick 1: {log}"));
        assert!(
            first.ends_with(", second sends: 2, store calls: 6"),
            "{log}"
        );
        assert_eq!(log.matches("second sends").count(), 1, "{log}");
    }

    #[test]
    fn a_volume_listing_that_answers_behind_a_pause_past_the_bound_starts_the_error_run_anew() {
        let base = Shape {
            read_us: READ_US,
            ..Shape::default()
        };
        let bound_us = 2 * DEADLINE_US + TICK_US;
        let waited = |wait_us| Shape { wait_us, ..base };
        let ahead = Shape {
            instance_wait_us: bound_us + 1,
            ..base
        };
        let late = [
            "VolumeImpaired",
            "VolumeImpaired",
            "VolumeImpaired",
            "Replacing",
        ];
        let shapes = [
            ("wait-hour", waited(3_600_000_000), Some(late)),
            ("wait-past", waited(bound_us + 1), Some(late)),
            ("wait-instances-past", ahead, Some(late)),
            ("wait-bound", waited(bound_us), None),
            ("wait-9900-ms", waited(9_900_000), None),
        ];
        for (name, shape, restarted) in shapes {
            let (code, log, states) = run(name, 2, TICK_US, shape);
            assert_eq!(code, Some(0), "{name}: {log}");
            let Some(restarted) = restarted else {
                assert_eq!(states, CONTINUED, "{name}: {log}");
                assert!(!log.contains("made no progress"), "{name}: {log}");
                assert!(!log.contains("tick started"), "{name}: {log}");
                continue;
            };
            assert_eq!(states, restarted, "{name}: {log}");
            let wait_us = shape.wait_us + shape.instance_wait_us;
            let line = format!("tick 2 made no progress for {wait_us} {STILL}");
            assert_eq!(log.matches("made no progress").count(), 1, "{name}: {log}");
            assert!(log.contains(&line), "{name}: {log}");
            let started_us = 7 * READ_US + wait_us;
            let gap = format!("tick started {started_us} us after the previous one");
            assert_eq!(log.matches("tick started").count(), 1, "{name}: {log}");
            assert!(log.contains(&gap), "{name}: {log}");
        }
    }

    #[test]
    fn two_listings_and_a_publish_and_its_print_each_end_the_time_a_standstill_counts() {
        let base = Shape {
            read_us: READ_US,
            ..Shape::default()
        };
        let bound_us = 2 * DEADLINE_US + TICK_US;
        let half_us = bound_us / 2 + 1;
        let listings = Shape {
            instances_us: half_us,
            listing_us: half_us,
            ..base
        };
        let published = Shape {
            publish_us: half_us,
            print_us: half_us,
            ..base
        };
        for (name, shape) in [("marks-listings", listings), ("marks-print", published)] {
            let (code, log, states) = run(name, 2, TICK_US, shape);
            assert_eq!(code, Some(0), "{name}: {log}");
            assert_eq!(states, CONTINUED, "{name}: {log}");
            assert!(!log.contains("made no progress"), "{name}: {log}");
            assert!(!log.contains("tick started"), "{name}: {log}");
        }
        let print_us = bound_us + 1;
        let still = Shape { print_us, ..base };
        let (code, log, states) = run("marks-print-still", 2, TICK_US, still);
        assert_eq!(code, Some(0), "{log}");
        assert_eq!(states, ["VolumeImpaired"; LAST_TICK], "{log}");
        for tick in 1..=LAST_TICK {
            let line = format!("tick {tick} made no progress for {print_us} {STILL}");
            assert!(log.contains(&line), "{log}");
        }
        let gap = format!(
            "tick started {} us after the previous one",
            7 * READ_US + print_us
        );
        assert_eq!(log.matches(&gap).count(), LAST_TICK - 1, "{log}");
    }

    #[test]
    fn a_line_on_a_slow_publish_that_blocks_past_the_bound_restarts_the_error_run() {
        let (publish_us, line_us) = (1_500_000, 2 * DEADLINE_US + TICK_US + 1);
        let shape = Shape {
            read_us: READ_US,
            publish_us,
            line_us,
            ..Shape::default()
        };
        let (code, log, states) = run("line-still", 2, TICK_US, shape);
        assert_eq!(code, Some(0), "{log}");
        assert_eq!(states, ["VolumeImpaired"; LAST_TICK], "{log}");
        let slow = "published and printed its status for 1500000 us, longer than tick_us";
        assert_eq!(log.matches(slow).count(), LAST_TICK, "{log}");
        for tick in 1..=LAST_TICK {
            let line = format!("tick {tick} made no progress for {line_us} {STILL}");
            assert!(log.contains(&line), "{log}");
        }
        let started_us = 7 * READ_US + publish_us + line_us;
        let gap = format!("tick started {started_us} us after the previous one");
        assert_eq!(log.matches(&gap).count(), LAST_TICK - 1, "{log}");
    }

    #[test]
    fn a_clock_reading_that_fails_at_a_mark_is_named_and_restarts_the_error_run() {
        let shape = Shape {
            read_us: READ_US,
            unread: true,
            ..Shape::default()
        };
        let (code, log, states) = run("mark-unread", 2, TICK_US, shape);
        assert_eq!(code, Some(0), "{log}");
        assert_eq!(states, RESTARTED, "{log}");
        let line = "tick 1: a reading of the boot clock failed at a mark of the tick's progress (no reading), \
                    so its listings count from its start";
        assert_eq!(log.matches(line).count(), 1, "{log}");
        assert!(!log.contains("made no progress"), "{log}");
        assert!(!log.contains(&u64::MAX.to_string()), "{log}");
        let gap = format!("tick started {} us after the previous one", 7 * READ_US);
        assert_eq!(log.matches("tick started").count(), 1, "{log}");
        assert!(log.contains(&gap), "{log}");
    }

    #[test]
    fn an_overrun_line_names_the_time_of_the_instances_the_volumes_and_the_store_with_its_reads() {
        let quick = Shape {
            read_us: 1_000,
            ..Shape::default()
        };
        let (listing_us, instances_us, raise_us) = (2_000_000, 2_000_000, 2_000_000);
        let slow = Shape {
            read_us: READ_US,
            ..quick
        };
        let shapes = [
            (
                "overrun-watermark",
                Shape { raise_us, ..slow },
                [4_800_000, 2_800_000],
                "instances 0 us, volumes 0 us, store 2800000 us in 7 reads",
                raise_us,
            ),
            (
                "overrun-store",
                slow,
                [2_800_000, 2_800_000],
                "instances 0 us, volumes 0 us, store 2800000 us in 7 reads",
                0,
            ),
            (
                "overrun-volumes",
                Shape {
                    listing_us,
                    ..quick
                },
                [2_007_000, 2_007_000],
                "instances 0 us, volumes 2000000 us, store 7000 us in 7 reads",
                0,
            ),
            (
                "overrun-instances",
                Shape {
                    instances_us,
                    ..quick
                },
                [2_007_000, 2_007_000],
                "instances 2000000 us, volumes 0 us, store 7000 us in 7 reads",
                0,
            ),
        ];
        for (name, shape, took_us, sources, raised_us) in shapes {
            let (code, log, _) = run(name, 2, TICK_US, shape);
            assert_eq!(code, Some(0), "{name}: {log}");
            for tick in 1..=LAST_TICK {
                let (took_us, watermark) = match tick {
                    1 => (took_us[0], format!("watermark {raised_us} us in 1 raises")),
                    _ => (took_us[1], "watermark 0 us in 0 raises".to_owned()),
                };
                let overrun = format!(
                    "kestrike-reconciler: tick {tick} took {took_us} us, longer than tick_us (1000000 us): \
                     {sources}, {watermark}, store calls: 4\n"
                );
                assert!(log.contains(&overrun), "{name}: {overrun}: {log}");
            }
        }
    }

    #[test]
    fn at_a_tick_period_of_1_ms_a_listing_that_ends_just_past_its_deadline_continues_the_error_run()
    {
        for (name, listing_us) in [
            ("deadline-10010-ms", 10_010_000),
            ("deadline-10020-ms", 10_020_000),
        ] {
            let shape = Shape {
                read_us: READ_US,
                listing_us,
                ..Shape::default()
            };
            let (code, log, states) = run(name, 2, 1_000, shape);
            assert_eq!(code, Some(0), "{name}: {log}");
            assert_eq!(states, CONTINUED, "{name}: {log}");
            assert!(!log.contains("made no progress"), "{name}: {log}");
            assert!(!log.contains("tick started"), "{name}: {log}");
        }
    }
}

/// These tests check when `volume-lost` fires across statuses that `run::serve` seals while one shard record is
/// unreadable.
mod unread_shards {
    use std::cell::Cell;

    use kestrike::failover::attachments::InstanceId;
    use kestrike::failover::records::{AttachmentEvent, ERA, EventKind, VolumeState};
    use kestrike::failover::report::status::ZonePart;
    use kestrike::failover::zone_loop::evidence::{
        ListedVolumeState, VolumeCondition, VolumeStatus,
    };

    use super::long_ticks::volume_record;
    use super::*;

    const HISTORY: &str = "KESTRIKE_RECONCILER_HISTORY";
    const READ_US: u64 = 400_000;
    const TICK_US: u64 = 1_000_000;
    const SHARDS: u32 = 4;
    const COMPLETENESS: [&str; 4] = [
        "zones.flags.reports",
        "zones.flags.instances",
        "zones.flags.volumes",
        "zones.flags.store",
    ];

    #[derive(Clone, serde::Serialize, serde::Deserialize)]
    pub(super) struct History {
        pub(super) ticks: usize,
        pub(super) shown: Vec<(u32, usize, Option<usize>, Shown)>,
        pub(super) unlisted: Vec<(usize, usize)>,
        pub(super) unread: Option<(u32, usize, usize)>,
        pub(super) bound: Option<u64>,
    }

    #[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
    pub(super) enum Shown {
        Error,
        ErrorUnvalued,
        Unvalued,
        Omitted,
    }

    pub(super) fn volume_of(shard: u32) -> String {
        format!("vol-{:02x}", shard + 9)
    }

    /// `tick` counts census reads.
    struct Table {
        reads: Rc<Cell<u64>>,
        tick: usize,
        unread: Option<(u32, usize, usize)>,
        items: BTreeMap<String, Item>,
    }

    impl Exchange for Table {
        fn get(&mut self, key: &str) -> Result<Option<Item>, Fault> {
            self.reads.set(self.reads.get() + 1);
            if key.starts_with("standbys#") {
                self.tick += 1;
            }
            let unread = self.unread.is_some_and(|(shard, first, last)| {
                key == format!("shard#{shard}") && (first..=last).contains(&self.tick)
            });
            if unread {
                return Err(Fault::Transport);
            }
            Ok(self.items.get(key).cloned())
        }

        fn write(&mut self, _: &str, _: &Write) -> Result<Version, Fault> {
            Err(Fault::Transport)
        }

        fn namespace(&self) -> Namespace {
            NAMESPACE
        }

        fn request_us(&self) -> Option<u64> {
            None
        }
    }

    struct Listing {
        scratch: PathBuf,
        listings: usize,
        history: History,
    }

    impl Refused for Listing {
        fn refused(&self) -> Option<String> {
            None
        }
    }

    impl VolumeSource for Listing {
        fn volumes(&mut self, _: Zone) -> Result<Vec<ListedVolume>, Unlisted> {
            self.listings += 1;
            let tick = self.listings;
            if tick > 1 {
                let sealed = self.scratch.join("state").join("status.sealed");
                fs::copy(sealed, self.scratch.join(format!("sealed-{}", tick - 1))).unwrap();
            }
            if tick == self.history.ticks {
                // SAFETY: `serve` installed the stop handler for SIGTERM before the loop's first tick.
                assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
            }
            if (self.history.unlisted.iter()).any(|(first, last)| (first..=last).contains(&&tick)) {
                return Err(Unlisted);
            }
            let spans = &self.history.shown;
            let shown = |shard: u32| {
                let span = spans.iter().find(|&&(of, first, last, _)| {
                    of == shard && tick >= first && last.is_none_or(|last| tick <= last)
                });
                span.map(|&(.., shown)| shown)
            };
            let listed = (1..=SHARDS).filter_map(|shard| {
                let owner = || vec![format!("i-{:017x}", 10 + shard.min(2))];
                let (state, status, attachments) = match shown(shard) {
                    Some(Shown::Omitted) => return None,
                    Some(Shown::Error) => {
                        (ListedVolumeState::Error, VolumeStatus::Impaired, Vec::new())
                    }
                    Some(Shown::ErrorUnvalued) => (
                        ListedVolumeState::Error,
                        VolumeStatus::InsufficientData,
                        Vec::new(),
                    ),
                    Some(Shown::Unvalued) => (
                        ListedVolumeState::InUse,
                        VolumeStatus::InsufficientData,
                        owner(),
                    ),
                    None => (ListedVolumeState::InUse, VolumeStatus::Ok, owner()),
                };
                Some(ListedVolume {
                    volume: VolumeId::new(&volume_of(shard)).unwrap(),
                    condition: VolumeCondition { state, status },
                    attachments,
                    units: 64,
                    layout: None,
                })
            });
            Ok(listed.collect())
        }
    }

    #[test]
    fn child() {
        let Some(scratch) = child_of("unread_shards::child") else {
            return;
        };
        let service = config::load(&scratch.join("config.json")).unwrap();
        let history: History = serde_json::from_str(&std::env::var(HISTORY).unwrap()).unwrap();
        let item = |value: Vec<u8>| Item {
            version: Version::FIRST,
            value,
        };
        let mut items = BTreeMap::new();
        for shard in 1..=SHARDS {
            let volume = volume_of(shard);
            let record = ShardRecord {
                shard: Shard::new(shard).unwrap(),
                active: VolumeId::new(&volume).unwrap(),
                owner: Host::new(10 + u64::from(shard.min(2))).unwrap(),
                ..shard_record()
            };
            items.insert(format!("shard#{shard}"), item(record.encode()));
            let mut record = volume_record(&volume, shard);
            if let Some(number) = history.bound {
                (record.state, record.next) = (VolumeState::Active, 1);
                record.events.push(AttachmentEvent {
                    seq: 0,
                    kind: EventKind::Attach,
                    host: Host::new(10 + u64::from(shard.min(2))).unwrap(),
                    era: ERA,
                    instance: InstanceId::new(&format!("i-{number:017x}")),
                });
            }
            items.insert(format!("volume#{volume}"), item(record.encode()));
        }
        let reads = Rc::new(Cell::new(0));
        let table = Table {
            reads: reads.clone(),
            tick: 0,
            unread: history.unread,
            items,
        };
        let volumes = Listing {
            scratch: scratch.clone(),
            listings: 0,
            history,
        };
        let instances = FakeInstances(Log::default(), false);
        let clock = || Ok(reads.get() * READ_US);
        let none = || None::<CallFaults>;
        let exit = run::serve(
            &service,
            || Ok((table, none)),
            instances,
            volumes,
            clock,
            run::wall_us,
        );
        std::process::exit(i32::from(exit.code()));
    }

    pub(super) fn sealed(name: &str, history: &History) -> Vec<ZonePart> {
        let scratch = Scratch::new(name);
        ran(&scratch, name, history);
        runs::sealed_parts(&scratch, history.ticks)
    }

    fn ran(scratch: &Scratch, name: &str, history: &History) -> String {
        let config = scratch.config(|config| config["tick_us"] = json!(TICK_US));
        let layout = json!({ "units": 64, "slots": 3, "slot_units": 3, "entries": 64 });
        scratch.directory(|directory| {
            let listed = (1..=SHARDS).map(|shard| json!({ "shard": shard, "layout": layout }));
            directory["shards"] = listed.collect();
        });
        let init = command("init", &config);
        assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
        let log = fs::File::create(scratch.path().join("stderr")).unwrap();
        let mut command = Command::new("/proc/self/exe");
        command
            .args([
                "unread_shards::child",
                "--exact",
                "--nocapture",
                "--test-threads",
                "1",
            ])
            .env(CHILD, scratch.path())
            .env(HISTORY, serde_json::to_string(history).unwrap())
            .stdout(Stdio::null())
            .stderr(Stdio::from(log));
        let mut child = ServiceChild(command.spawn().unwrap());
        let code = exit_code(&mut child);
        let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
        assert_eq!(code, Some(0), "{name}: {log}");
        log
    }

    pub(super) fn fires(id: &str, parts: &[ZonePart]) -> Vec<u64> {
        let catalog = "../kestrike/src/failover/report/alarms.json";
        let catalog = read_json(&Path::new(env!("CARGO_MANIFEST_DIR")).join(catalog));
        let rows = catalog["rows"].as_array().unwrap();
        let row = rows.iter().find(|row| row["id"] == id);
        let row = row.unwrap_or_else(|| panic!("the catalog holds no row {id}"));
        assert_eq!(
            (&row["source"], &row["condition"]),
            (&json!("status"), &json!({ "op": "positive" })),
            "{id}"
        );
        let window = row["window"]["reports"].as_u64().unwrap();
        assert_eq!(row["window"], json!({ "reports": window }), "{id}");
        let rising = match row.get("again") {
            None => false,
            Some(again) => {
                assert_eq!((again, window), (&json!({ "reports": 0 }), 1), "{id}");
                true
            }
        };
        let filters = |name: &str| -> Vec<Value> {
            let filters = row[name].as_array().unwrap();
            for filter in filters {
                let field = filter["field"].as_str().unwrap();
                assert!(COMPLETENESS.contains(&field), "{id}: {name} on {field}");
            }
            filters.clone()
        };
        let (guards, wheres) = (filters("guard"), filters("where"));
        let (mut run, mut latched, mut last) = (0, false, None);
        let mut fired = Vec::new();
        for part in parts {
            let view = part::view(part);
            let read = |field: &Value| {
                let path = field.as_str().unwrap().strip_prefix("zones.").unwrap();
                path.split('.')
                    .fold(&view, |at, member| &at[member])
                    .clone()
            };
            let held = |filter: &Value| {
                filter["in"]
                    .as_array()
                    .unwrap()
                    .contains(&read(&filter["field"]))
            };
            let partial = guards.iter().any(held);
            let wanted = wheres.iter().all(held);
            let count = read(&row["signal"]).as_u64().unwrap();
            let above = last.is_none_or(|last| count > last);
            if partial && !(wanted && count > 0 && above) {
                continue;
            }
            if !wanted || count == 0 {
                (run, latched, last) = (0, false, None);
                continue;
            }
            let rose = rising && last.is_some() && above;
            run += 1;
            let starts = run >= window && !latched;
            latched |= run >= window;
            if rising {
                last = Some(count);
            }
            if starts || rose {
                fired.push(part.tick);
            }
        }
        fired
    }

    #[test]
    fn each_lost_volume_pages_once_while_ticks_leave_a_shard_unread() {
        let second = History {
            ticks: 110,
            shown: vec![(1, 21, Some(60), Shown::Error), (2, 71, None, Shown::Error)],
            unlisted: Vec::new(),
            unread: Some((3, 1, 110)),
            bound: None,
        };
        let parts = sealed("second-loss", &second);
        assert!(
            parts.iter().all(|part| !part.flags.store),
            "every tick leaves shard 3 unread"
        );
        assert_eq!(fires("volume-lost", &parts), [22, 72]);

        let own = History {
            ticks: 110,
            shown: vec![(1, 21, None, Shown::Error)],
            unlisted: Vec::new(),
            unread: Some((1, 40, 49)),
            bound: None,
        };
        let parts = sealed("own-shard-unread", &own);
        let unread = parts.iter().filter(|part| !part.flags.store);
        let unread: Vec<u64> = unread.map(|part| part.tick).collect();
        assert_eq!(unread, (40..=49).collect::<Vec<u64>>());
        assert_eq!(fires("volume-lost", &parts), [22]);
    }

    #[test]
    fn a_run_over_a_table_that_binds_no_instance_of_the_directory_names_both_once() {
        for (name, bound, named) in [("bound-elsewhere", 0x900, 1), ("bound-here", 11, 0)] {
            let scratch = Scratch::new(name);
            let history = History {
                ticks: 4,
                shown: Vec::new(),
                unlisted: Vec::new(),
                unread: None,
                bound: Some(bound),
            };
            let log = ran(&scratch, name, &history);
            let line = format!(
                "kestrike-reconciler: tick 1: no live attach entry in store table \"kestrike-store\" names an instance \
                 of this zone in directory file {}, so the loop holds every step\n",
                scratch.path().join("directory.json").display()
            );
            assert_eq!(log.matches(&line).count(), named, "{name}: {log}");
            assert_eq!(
                log.matches("holds every step").count(),
                named,
                "{name}: {log}"
            );
        }
    }
}

mod unjudged_volumes {
    use super::unread_shards::{History, Shown, fires, sealed};

    const NONE: [u64; 0] = [];

    #[test]
    fn a_volume_in_state_error_with_no_status_value_pages_at_its_second_listing() {
        let history = History {
            ticks: 60,
            shown: vec![(2, 21, None, Shown::ErrorUnvalued)],
            unlisted: Vec::new(),
            unread: None,
            bound: None,
        };
        let parts = sealed("error-unvalued", &history);
        assert!(
            parts
                .iter()
                .all(|part| part.flags.store && part.flags.volumes)
        );
        assert_eq!(parts[19].volumes, [4, 0, 0, 0]);
        assert_eq!(parts[20].volumes, [3, 1, 0, 0]);
        for part in &parts[21..] {
            assert_eq!(part.volumes, [3, 0, 1, 0], "tick {}", part.tick);
        }
        assert_eq!(fires("volume-lost", &parts), [22]);
        assert_eq!(fires("volume-unjudged", &parts), NONE);
    }

    #[test]
    fn a_volume_the_listing_omits_raises_volume_unjudged_at_its_36th_status_and_no_page() {
        let history = History {
            ticks: 80,
            shown: vec![(2, 21, None, Shown::Omitted)],
            unlisted: Vec::new(),
            unread: None,
            bound: None,
        };
        let parts = sealed("omitted", &history);
        assert!(
            parts
                .iter()
                .all(|part| part.flags.store && part.flags.volumes)
        );
        assert_eq!(parts[19].volumes, [4, 0, 0, 0]);
        for part in &parts[20..] {
            assert_eq!(part.volumes, [3, 0, 0, 1], "tick {}", part.tick);
        }
        assert_eq!(fires("volume-unjudged", &parts), [56]);
        assert_eq!(fires("volume-lost", &parts), NONE);
    }

    #[test]
    fn a_status_value_that_arrives_within_35_statuses_raises_no_ticket_and_the_36th_raises_one() {
        let cases: [(usize, Vec<u64>); 3] = [(50, vec![]), (55, vec![]), (56, vec![56])];
        for (last, fired) in cases {
            let history = History {
                ticks: 70,
                shown: vec![(2, 21, Some(last), Shown::Unvalued)],
                unlisted: Vec::new(),
                unread: None,
                bound: None,
            };
            let parts = sealed(&format!("unvalued-{last}"), &history);
            for part in &parts {
                let unknown = u32::from((21..=last as u64).contains(&part.tick));
                assert_eq!(part.volumes, [4 - unknown, 0, 0, unknown], "{last}");
            }
            assert_eq!(fires("volume-unjudged", &parts), fired, "{last}");
            assert_eq!(fires("volume-lost", &parts), NONE, "{last}");
        }
    }

    #[test]
    fn a_deleted_lost_volume_ends_the_page_s_firing_and_raises_volume_unjudged_36_statuses_on() {
        let history = History {
            ticks: 110,
            shown: vec![
                (2, 21, Some(60), Shown::Error),
                (2, 61, None, Shown::Omitted),
            ],
            unlisted: Vec::new(),
            unread: None,
            bound: None,
        };
        let parts = sealed("deleted", &history);
        for part in &parts[21..60] {
            assert_eq!(part.volumes, [3, 0, 1, 0], "tick {}", part.tick);
        }
        for part in &parts[60..] {
            assert_eq!(part.volumes, [3, 0, 0, 1], "tick {}", part.tick);
        }
        assert_eq!(fires("volume-lost", &parts), [22]);
        assert_eq!(fires("volume-unjudged", &parts), [96]);
    }

    #[test]
    fn a_tick_that_leaves_a_shard_unread_counts_toward_volume_unjudged_and_its_zero_ends_no_run() {
        let beside = History {
            ticks: 80,
            shown: vec![(2, 21, None, Shown::Omitted)],
            unlisted: Vec::new(),
            unread: Some((3, 1, 80)),
            bound: None,
        };
        let parts = sealed("omitted-beside-unread", &beside);
        assert!(parts.iter().all(|part| !part.flags.store));
        assert_eq!(fires("volume-unjudged", &parts), [56]);

        let own = History {
            ticks: 80,
            shown: vec![(2, 21, None, Shown::Omitted)],
            unlisted: Vec::new(),
            unread: Some((2, 30, 34)),
            bound: None,
        };
        let parts = sealed("omitted-own-unread", &own);
        for part in &parts[20..] {
            let unread = (30..=34).contains(&part.tick);
            assert_eq!(part.flags.store, !unread, "tick {}", part.tick);
            assert_eq!(part.volumes[3], u32::from(!unread), "tick {}", part.tick);
        }
        assert_eq!(fires("volume-unjudged", &parts), [61]);
    }

    #[test]
    fn a_volume_listing_that_fails_for_36_statuses_raises_volume_unjudged_at_the_36th() {
        let history = History {
            ticks: 90,
            shown: Vec::new(),
            unlisted: vec![(21, 70)],
            unread: None,
            bound: None,
        };
        let parts = sealed("unlisted", &history);
        for part in &parts {
            let failed = (21..=70).contains(&part.tick);
            let flags = (part.flags.volumes, part.flags.store);
            assert_eq!(flags, (!failed, true), "tick {}", part.tick);
            let unknown = if failed { 4 } else { 0 };
            assert_eq!(part.volumes[3], unknown, "tick {}", part.tick);
        }
        assert_eq!(fires("volume-unjudged", &parts), [56]);
    }

    #[test]
    fn a_volume_the_listing_omits_raises_volume_unjudged_through_a_listing_that_fails_each_fifth_tick()
     {
        let fifths = || (5..=90).step_by(5).map(|tick| (tick, tick)).collect();
        let omitted = |shown| History {
            ticks: 90,
            shown,
            unlisted: fifths(),
            unread: None,
            bound: None,
        };
        let parts = sealed(
            "omitted-fifths",
            &omitted(vec![(2, 21, None, Shown::Omitted)]),
        );
        for part in &parts {
            let failed = part.tick % 5 == 0;
            assert_eq!(part.flags.volumes, !failed, "tick {}", part.tick);
            let unknown = if failed { 4 } else { u32::from(part.tick > 20) };
            assert_eq!(part.volumes[3], unknown, "tick {}", part.tick);
        }
        assert_eq!(fires("volume-unjudged", &parts), [55]);

        let parts = sealed("listed-fifths", &omitted(Vec::new()));
        assert_eq!(fires("volume-unjudged", &parts), NONE);
    }
}

#[path = "service/listed_disks.rs"]
mod listed_disks;

#[path = "service/viewers.rs"]
mod viewers;

#[path = "service/undecoded_lookups.rs"]
mod undecoded_lookups;

#[path = "service/running_file.rs"]
mod running_file;
