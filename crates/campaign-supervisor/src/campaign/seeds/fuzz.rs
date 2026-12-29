//! `campaign fuzz` runs the archived worker's `campaign` fuzz target in
//! pens for a set time against a persistent corpus. After the workers
//! finish, the run starts the corpus merge if the stop flag is clear at
//! merge start.
//!
//! A fuzz root is a directory only this user can write, held by one
//! command at a time. `fuzz.json` holds the next run's number, the last
//! run started with its build, each failure key's count, the caught and
//! missed controls with their alarm, and the count of consecutive
//! unadopted merges of runs that reached their deadline; `findings.jsonl`
//! and `failures/ID/` hold the findings [`intake`] files, and `control/`
//! the last control's; `corpus/` is libFuzzer's output directory;
//! `runs/N/` holds run `N`'s seeds, each worker's artifact directory
//! `wK/` and output `wK.stderr`, the merge's `merge/`, `merge.txt` and
//! `merge.stderr`, and `run.json`, the run's record.
//! [`intake`] moves corpus files into `corpus.intake/` for comparison
//! with a failing input's bytes.
//!
//! Before [`opened`] and [`Session::advance`] write under the root, a run
//! claims the root and the pens of its delegated cgroup root, checks the
//! pens' summed limits, verifies the archive and runs the [`merging`]
//! probe. [`Session::advance`] stores the advanced run number before it
//! creates `runs/N/`, so each number names one run, a killed one included,
//! and each seed writer writes into a new directory. Before any fuzz
//! worker, [`Session::controlled`] runs the planted control through the
//! same intake and checks the worker's coverage counters, and a run whose
//! control was missed starts none. The monitor bounds each worker by
//! [`Bounds`]. SIGINT, SIGTERM, a failed worker thread, the [`FAILED`]th
//! failed worker or a failure past the key table stops the run: every
//! worker gets SIGTERM, and a merge starts only when no stop has come by
//! its start.
//! [`Session::merged`] adopts a merge by a swap whose cut by a process
//! kill [`recovered`] repairs at the next start.
//! A missed control sets the record's alarm. [`opened`] holds every
//! later start of a root whose record carries the alarm, so `control/`
//! keeps the files of the missed control.
//!
//! The run verifies the archive again, writes `run.json` and replaces
//! `fuzz.json`; a failed closing verification exits 4 and later runs of
//! the root proceed, since a fuzz root accepts any build. The command
//! replaces each record as a whole, so a reader sees a complete old or
//! new version. Outside its delegated cgroup root, a run writes only
//! under its fuzz root.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::pen::{self, Limits, Pen};
use super::{Error, archived, claim, end, fit, gated, held, invalid, outside_archive};
use crate::archive::Program;
use crate::record::{Digest, Provenance, Text};
use crate::store::cgroup::Root;
use crate::store::{Found, HeldDir, present_host, regular_files, remove_tree};

mod intake;

use intake::{Base, Failure, Filed, Origin, RERUN, Unhanded};

/// The ending of a run whose planted control was missed, for which the
/// command exits 1.
const MISSED: &str = "control missed";

/// Whether `ran`, a run's record, ends with a missed control.
pub(in crate::campaign) fn missed(ran: &Value) -> bool {
    ran["ending"] == MISSED
}

/// The failed workers after which a run ends.
const FAILED: u64 = 16;

/// The text a worker built with libFuzzer's coverage counters prints at
/// its start.
const COUNTERS: &str = "inline 8-bit counters";

/// The default of `--memory`, each pen's memory limit in bytes.
pub(in crate::campaign) const MEMORY: u64 = 8 << 30;

/// The longest `--for`: libFuzzer reads `-max_total_time` as an `int`.
pub(in crate::campaign) const SECONDS: u64 = i32::MAX as u64;

/// The run directories a root keeps, the new run's among them.
const RUNS_KEPT: usize = 16;

const SEEDS_WAIT: Duration = Duration::from_secs(60);

/// How often the monitor reads signals, limits and output sizes.
const POLL: Duration = Duration::from_millis(100);

/// The largest `fuzz.json`, in bytes, that [`read`] accepts.
const RECORD_BOUND: u64 = 1 << 20;

/// The bytes at the end of a worker's output read for its counts line.
const TAIL: u64 = 64 << 10;

/// The bytes at the start of the control worker's output read for its
/// [`COUNTERS`] line, which libFuzzer prints as it starts.
const START: u64 = 1 << 20;

const LIMITS: [&str; 2] = ["-max_len=65536", "-timeout=60"];

/// Returns libFuzzer's `-rss_limit_mb` for the pen's byte limit: three
/// quarters of it in MiB, raised to 1 MiB when needed because 0 disables
/// the check. libFuzzer reads its RSS once a second, and the kernel
/// charges the pen for memory outside that RSS, so the gap between the
/// RSS threshold and the pen limit gives libFuzzer room to report an
/// out-of-memory input and write its artifact before the kernel kills
/// every process of the pen, a merge's outer process included.
fn rss_limit_mb(memory: u64) -> u64 {
    ((memory - memory / 4) >> 20).max(1)
}

const COUNTS: &str = "fuzz: campaign ";

/// The limits the monitor holds a run's workers and its merge to.
#[derive(Clone, Copy, Debug)]
struct Bounds {
    /// How long past the deadline, or past a stop, a worker may run.
    grace: Duration,
    merge: Duration,
    /// The bytes a worker's output file may hold.
    output: u64,
}

impl Bounds {
    /// The bound a process with `output` bytes of output has passed at
    /// `now` under its kill time `limit`: `time` takes precedence over
    /// `output`.
    fn passed(&self, now: Instant, limit: Instant, output: u64) -> Option<&'static str> {
        if now > limit {
            Some("time")
        } else {
            (output > self.output).then_some("output")
        }
    }
}

const BOUNDS: Bounds = Bounds {
    grace: Duration::from_secs(180),
    merge: Duration::from_secs(1_800),
    output: 64 << 20,
};

/// What `campaign fuzz` runs and how much of the host it uses.
pub(in crate::campaign) struct Plan {
    pub root: PathBuf,
    pub archive: PathBuf,
    /// The run's length in seconds, each worker's `-max_total_time`.
    pub seconds: u64,
    pub workers: u64,
    /// The delegated cgroup the run divides into one pen per worker.
    pub cgroup: PathBuf,
    /// Each pen's memory limit in bytes and its process limit.
    pub memory: u64,
    pub processes: u64,
}

/// `fuzz.json`: what a root carries from one run to the next.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Record {
    /// The number the next run takes.
    next: u64,
    /// The merges in a row, each of a run that reached its deadline, that
    /// left the corpus in place.
    failed_merges: u64,
    /// The last run started, whose failure files the next start takes in.
    last: Option<Last>,
    /// Absent, like `alarm`, from a record written before any control.
    #[serde(default)]
    control: Controls,
    /// A run's control was missed. It stays set.
    #[serde(default)]
    alarm: bool,
    /// Each key's failures, [`super::OTHER`] among them.
    #[serde(default, deserialize_with = "counted")]
    keys: BTreeMap<String, u64>,
}

fn counted<'de, D: serde::Deserializer<'de>>(source: D) -> Result<BTreeMap<String, u64>, D::Error> {
    struct Keys;
    impl<'de> serde::de::Visitor<'de> for Keys {
        type Value = BTreeMap<String, u64>;

        fn expecting(&self, text: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            text.write_str("a map of each key to its count")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut keys = BTreeMap::new();
            while let Some((key, count)) = map.next_entry::<String, u64>()? {
                if super::key(&key) != key || count == 0 || keys.insert(key, count).is_some() {
                    return Err(serde::de::Error::custom(
                        "keys holds a key twice, a key past the key bound or a count of 0",
                    ));
                }
            }
            Ok(keys)
        }
    }
    source.deserialize_map(Keys)
}

/// The state the record lock of a [`Session`] guards.
struct Filing {
    /// `fuzz.json` as the run last stored it.
    /// If publication returns an error after syncing a root directory's
    /// rename, `keys` still counts that directory's key.
    record: Record,
    /// Each base and key whose first failure a thread stages outside
    /// the lock. A thread filing the same `(base, key)` before the key's
    /// directory exists waits on [`Session::stored`] until the entry
    /// leaves `storing`.
    storing: BTreeSet<(PathBuf, String)>,
    /// `refused` holds the `(base, key)` pairs whose staging or publication
    /// failed with `failures/ID` vacant or occupied by a different entry.
    refused: BTreeSet<(PathBuf, String)>,
    charged: BTreeSet<String>,
}

/// A started run's number and its archive's build digest.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Last {
    run: u64,
    build: Text,
    /// The run's directories whose handoff the run refused: `wK`, `merge`,
    /// or the run's number for `runs/N`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    refused: Vec<String>,
}

/// The runs whose planted control was caught and missed.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Controls {
    caught: u64,
    missed: u64,
}

/// The archived worker as a run starts it.
struct Worker {
    /// The archived executable and the variables the approved command sets.
    program: Program,
    environment: Vec<(OsString, Option<OsString>)>,
    /// This executable, whose `gate` subcommand starts each worker once it
    /// is in its pen.
    gate: PathBuf,
    /// The archive's build digest and its build record's provenance.
    build: Text,
    provenance: Provenance,
}

/// One process the monitor watches: the control worker, a fuzz worker, a
/// merge or a rerun.
struct Job<'a> {
    arguments: Vec<OsString>,
    log: PathBuf,
    /// `beside` anchors resolution of the final component of `log`.
    beside: &'a crate::store::HeldDir,
    artifacts: &'a crate::store::NewDir,
    limit: Instant,
}

struct Running {
    child: Child,
    pen: Arc<Pen>,
    /// The file its output goes to.
    log: crate::store::Output,
    /// When the monitor kills the pen: the job's limit, or the time a stop
    /// came plus [`Bounds::grace`] when that is earlier.
    limit: Instant,
    /// The bound the monitor killed the pen at; `time` covers a kill at
    /// the job's limit and one a grace period after a stop.
    killed: Option<&'static str>,
    stopped: bool,
}

type Slot = Mutex<Option<Running>>;

/// How a watched process ended.
#[derive(Debug)]
struct Ended {
    /// Its exit status; `None` when the wait for it failed.
    status: Option<ExitStatus>,
    killed: Option<&'static str>,
    /// Whether the pen's out-of-memory kill count rose while the process
    /// ran.
    out_of_memory: bool,
    counts: Option<String>,
    /// The file name of the process's output. `run.json` records it for
    /// each worker and the merge, whose output lies in the run's
    /// directory. Removing the `.stderr` suffix yields the artifact
    /// directory name.
    output: String,
    /// The monitor sent it the run's stop, so its end is no failure.
    stopped: bool,
    /// How intake filed its failure.
    filed: Option<Filed>,
}

impl Ended {
    /// Whether the process failed: it ended otherwise than with exit 0,
    /// for a cause other than the run's stop.
    fn failed(&self) -> bool {
        !self.stopped && !self.status.is_some_and(|status| status.success())
    }

    fn value(&self) -> Value {
        use std::os::unix::process::ExitStatusExt;
        json!({
            "code": self.status.and_then(|status| status.code()),
            "signal": self.status.and_then(|status| status.signal()),
            "killed": self.killed,
            "out_of_memory": self.out_of_memory,
            "counts": self.counts,
            "output": self.output,
            "key": self.filed.as_ref().map(|filed| &filed.key),
            "rerun": self.filed.as_ref().and_then(|filed| filed.rerun),
        })
    }
}

/// What a run did once its control ended.
struct Ran {
    /// What ended the run before its workers and its merge ended, as
    /// [`ending`] names it, else the cause [`Session::stop`] names, else
    /// `deadline`.
    ending: &'static str,
    /// The end of each fuzz worker that started, replacements included;
    /// empty for a run whose control was missed or interrupted.
    workers: Vec<Ended>,
    /// The corpus's files once the workers ended, or once the control
    /// ended for a run that started none.
    after: u64,
    /// The merge, `None` for a run that started none.
    merge: Option<Merged>,
}

/// How a run's planted control ended.
#[derive(Debug, PartialEq, Eq)]
enum Control {
    /// Its worker ended on its own and [`intake::caught`] accepted it.
    Caught,
    /// It ran to its end with any other result, or the run killed its
    /// worker at a bound.
    Missed,
    /// A stop kept it from starting, or ended its worker or its rerun.
    Interrupted,
}

struct Merged {
    ended: Ended,
    /// Why the run kept its corpus; `None` for an adopted merge.
    cause: Option<String>,
    files: u64,
    /// The attempts its `MERGE-OUTER` line reports: one more than the
    /// inner processes a failing input ended.
    attempts: Option<u64>,
}

/// One run of a root, from its number's claim to its records.
struct Session<'a> {
    plan: &'a Plan,
    worker: &'a Worker,
    /// `root` keeps referring to the admitted directory even if its path
    /// later names another entry.
    root: &'a crate::store::HeldDir,
    number: u64,
    directory: PathBuf,
    /// The record lock over `fuzz.json` and the keys being staged.
    filing: Mutex<Filing>,
    /// Wakes the intakes waiting on a key once the thread staging the
    /// key's first failure has published it or returned an error.
    stored: Condvar,
    /// The record of the entries that intake holds in `corpus.intake/`, and
    /// the number of the next entry's name. `Session::intake` keeps this
    /// lock for the whole of `discarded`: `Hold::restored` moves back each
    /// entry that the record does not name, so a second discard waits until
    /// the first has recorded its own.
    discarding: Mutex<intake::Discards>,
    /// The corpus's files when the run takes its number, once a killed
    /// run's files are filed.
    before: AtomicU64,
    /// When the run's seed writer returned, in seconds since the epoch.
    started: AtomicU64,
    bounds: Bounds,
    limits: Limits,
    /// Why the run stops, set once: `signal`, `failure` of a thread,
    /// `failed workers` or `key table full`. Once it is set
    /// no process starts, and the monitor sends SIGTERM to each one.
    stop: OnceLock<&'static str>,
    /// The failed workers, and the next replacement's directory number.
    failed: AtomicU64,
    next: AtomicU64,
    run: OnceLock<crate::store::NewDir>,
}

/// Accepts a root and an archive path whose bytes are all in
/// `A-Za-z0-9/._=,-`, the bytes a merge's shell line passes as they are.
///
/// # Errors
///
/// [`Error::Rejected`] naming a path with another byte, or an empty one.
pub(in crate::campaign) fn accepted(root: &Path, archive: &Path) -> Result<(), Error> {
    for (name, path) in [("root", root), ("archive", archive)] {
        let bytes = path.as_os_str().as_encoded_bytes();
        let plain = bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/._=,-".contains(byte));
        if bytes.is_empty() || !plain {
            return Err(Error::Rejected(format!(
                "the fuzz {name} {} must be nonempty and hold only the bytes A-Za-z0-9/._=,-, \
                 since the merge passes it to a shell unquoted",
                path.display()
            )));
        }
    }
    Ok(())
}

fn seconds_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// `PENDING` names the file under a fuzz root that holds a [`Swap`].
const PENDING: &str = "corpus.swap";

/// The record [`PENDING`] holds, by the inodes of the directories it
/// names. `Earlier` is the record of an earlier build, which names the
/// merged directory and leaves the replaced corpus unrecorded. `Kept`
/// names the directory that stays at `corpus` while a start or a swap
/// removes the other corpus directories, and the one it removes at
/// `corpus.old`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Swap {
    Full { merged: u64, original: u64 },
    Merged(u64),
    Original(u64),
    Earlier(u64),
    Kept { kept: u64, backup: Option<Backup> },
}

/// The inode of the directory a [`Swap::Kept`] record names at
/// `corpus.old`, in one of the two states of that directory's removal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Backup {
    Filled(u64),
    Emptied(u64),
}

impl Backup {
    fn inode(self) -> u64 {
        match self {
            Self::Filled(inode) | Self::Emptied(inode) => inode,
        }
    }
}

impl Swap {
    fn text(self) -> String {
        match self {
            Self::Full { merged, original } => format!("merged {merged}\noriginal {original}\n"),
            Self::Merged(merged) => format!("merged {merged}\n"),
            Self::Original(original) => format!("original {original}\n"),
            Self::Earlier(merged) => format!("{merged}\n"),
            Self::Kept { kept, backup: None } => format!("kept {kept}\n"),
            Self::Kept {
                kept,
                backup: Some(Backup::Filled(backup)),
            } => format!("kept {kept}\nbackup {backup}\n"),
            Self::Kept {
                kept,
                backup: Some(Backup::Emptied(backup)),
            } => format!("kept {kept}\nemptied {backup}\n"),
        }
    }

    /// `parsed` reads the lines `merged <inode>` and `original <inode>`,
    /// either line alone, `kept <inode>` with or without a line
    /// `backup <inode>` or `emptied <inode>`, `<inode>` alone and
    /// `<device> <inode>`, each line ended by one newline. The last two
    /// forms give `Earlier`. Each number must match its parsed `u64`'s
    /// `to_string()` output.
    fn parsed(text: &str) -> Option<Self> {
        let number = |field: &str| {
            let number = field.parse::<u64>().ok()?;
            (number.to_string() == field).then_some(number)
        };
        let lines: Vec<&str> = text.strip_suffix('\n')?.split('\n').collect();
        Some(match lines.as_slice() {
            [first, second] => match first.split_once(' ')? {
                ("merged", merged) => {
                    let merged = number(merged)?;
                    let original = number(second.strip_prefix("original ")?)?;
                    if merged == original {
                        return None;
                    }
                    Self::Full { merged, original }
                }
                ("kept", kept) => {
                    let kept = number(kept)?;
                    let (tag, backup) = second.split_once(' ')?;
                    let backup = number(backup)?;
                    if backup == kept {
                        return None;
                    }
                    Self::Kept {
                        kept,
                        backup: Some(match tag {
                            "backup" => Backup::Filled(backup),
                            "emptied" => Backup::Emptied(backup),
                            _ => return None,
                        }),
                    }
                }
                _ => return None,
            },
            [line] => match line.split_once(' ') {
                Some(("merged", merged)) => Self::Merged(number(merged)?),
                Some(("kept", kept)) => Self::Kept {
                    kept: number(kept)?,
                    backup: None,
                },
                Some(("original", original)) => Self::Original(number(original)?),
                Some((device, inode)) => {
                    number(device)?;
                    Self::Earlier(number(inode)?)
                }
                None => Self::Earlier(number(line)?),
            },
            _ => return None,
        })
    }

    /// Whether the record names the directories of inode `here` at
    /// `corpus` and `there` at `corpus.old`. Beside the merged corpus,
    /// `Earlier` alone admits a directory at `corpus.old` that the
    /// record leaves unnamed.
    fn names(self, here: Option<u64>, there: Option<u64>) -> bool {
        match (self, here, there) {
            (Self::Full { merged, original }, Some(here), Some(there)) => {
                merged == here && original == there
            }
            (Self::Full { merged, original }, Some(here), None) => {
                merged == here || original == here
            }
            (Self::Full { original, .. } | Self::Original(original), None, Some(there)) => {
                original == there
            }
            (Self::Merged(named) | Self::Original(named), Some(here), None) => named == here,
            (Self::Earlier(merged), Some(here), _) => merged == here,
            (Self::Kept { kept, backup }, Some(here), there) => {
                kept == here && (there.is_none() || there == backup.map(Backup::inode))
            }
            _ => false,
        }
    }

    fn unresolved(
        self,
        here: Option<u64>,
        there: Option<u64>,
        spare: Option<u64>,
    ) -> Option<&'static str> {
        match self {
            Self::Full { original, .. } if spare == Some(original) => {
                Some("corpus.new gives the recorded original")
            }
            _ if !self.names(here, there) => Some(match (here, there) {
                (None, None) => "the root holds no corpus",
                _ => "the corpus directories are other directories than the recorded ones",
            }),
            // The names check confirms that `corpus` names the recorded merged
            // directory.
            Self::Merged(_) | Self::Earlier(_) if spare.is_some() => {
                Some("corpus.new holds a directory beside the recorded merged directory")
            }
            _ => None,
        }
    }
}

fn entry(text: &str) -> crate::store::Name {
    crate::store::Name::new(text).expect("an entry's name under the root is a store name")
}

fn foreign(name: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{name} names another directory than the one the run made for its merge"),
    )
}

/// # Errors
///
/// `unmoved` returns `InvalidData` when the presence or identity of the
/// directory at `name` differs from `read`.
fn unmoved(
    root: &crate::store::HeldDir,
    name: &crate::store::Name,
    read: Option<(u64, u64)>,
) -> io::Result<()> {
    if root.directory(name)?.map(|found| found.identity()) == read {
        return Ok(());
    }
    let reason = format!("{} changed behind its read", name.as_str());
    Err(io::Error::new(io::ErrorKind::InvalidData, reason))
}

/// # Errors
///
/// `pending` returns `InvalidData` for a record that [`Swap::parsed`]
/// refuses.
fn pending(root: &crate::store::HeldDir) -> io::Result<Option<Swap>> {
    let bytes = match root.read(&entry(PENDING), 64) {
        Ok(None) => return Ok(None),
        Ok(Some(bytes)) => bytes,
        Err(crate::store::Unreadable::Io(error)) => return Err(error),
        Err(unreadable) => {
            let reason = format!("{PENDING}: {unreadable}");
            return Err(io::Error::new(io::ErrorKind::InvalidData, reason));
        }
    };
    std::str::from_utf8(&bytes)
        .ok()
        .and_then(Swap::parsed)
        .map(Some)
        .ok_or_else(|| {
            let reason = format!("{PENDING} holds no directory inode");
            io::Error::new(io::ErrorKind::InvalidData, reason)
        })
}

/// Syncing `root` makes removal of [`PENDING`] durable.
fn settled(root: &crate::store::HeldDir) -> io::Result<()> {
    root.remove(&entry(PENDING))?;
    root.sync()
}

/// `settled_behind` removes [`PENDING`] only after `root.sync()` succeeds
/// and both entries match their expected identities. `None` denotes a
/// vacant name. `settled_behind` checks `corpus` last, so an identity
/// mismatch at `corpus` keeps the record if it persists until that final
/// check.
fn settled_behind(
    root: &crate::store::HeldDir,
    corpus: Option<(u64, u64)>,
    old: Option<(u64, u64)>,
) -> io::Result<()> {
    root.sync()?;
    unmoved(root, &entry("corpus.old"), old)?;
    unmoved(root, &entry("corpus"), corpus)?;
    settled(root)
}

fn written(root: &crate::store::HeldDir, record: Swap) -> io::Result<()> {
    root.replace(&entry(PENDING), record.text().as_bytes())
}

fn failed_as_well(first: &io::Error, failed: &str, later: &io::Error) -> io::Error {
    let reason = format!("{first}; {failed} failed as well: {later}");
    io::Error::new(first.kind(), reason)
}

/// `beside` returns `first` when the record write `pin` succeeded. If the
/// write failed, `beside` preserves `first.kind()` and reports both
/// errors.
fn beside(first: io::Error, pin: io::Result<()>) -> io::Error {
    match pin {
        Ok(()) => first,
        Err(unwritten) => failed_as_well(&first, &format!("the write of {PENDING}"), &unwritten),
    }
}

fn rolled(first: io::Error, pin: io::Result<()>, later: io::Result<()>) -> io::Error {
    match (pin, later) {
        (Ok(()), Err(late)) => late,
        (pin, Ok(())) => beside(first, pin),
        (pin, Err(late)) => {
            failed_as_well(&beside(first, pin), "a later step of the rollback", &late)
        }
    }
}

fn pinned(root: &crate::store::HeldDir, recorded: Option<Swap>, kept: Swap) -> io::Result<()> {
    match recorded {
        None | Some(Swap::Full { .. }) => written(root, kept),
        Some(_) => Ok(()),
    }
}

fn unbacked(
    root: &crate::store::HeldDir,
    kept: u64,
    backup: &crate::store::SubDir,
    emptied: bool,
) -> io::Result<()> {
    let old = entry("corpus.old");
    if !emptied {
        if !root.empty_dir(&old, backup)? {
            return Ok(());
        }
        let owed = Some(Backup::Emptied(backup.identity().1));
        written(root, Swap::Kept { kept, backup: owed })?;
    }
    root.remove_empty(&old, backup)
        .map_err(|refused| match refused.kind() {
            io::ErrorKind::DirectoryNotEmpty => {
                let reason = "corpus.old holds an entry behind its emptying: it is kept";
                io::Error::new(io::ErrorKind::InvalidData, reason)
            }
            _ => refused,
        })
}

/// On success, `root` contains `corpus/`. When [`PENDING`] exists,
/// recovery checks the observed directory inodes against the swap
/// record.
///
/// # Errors
///
/// Recovery returns `InvalidData` and keeps every directory and the
/// record when the observed directories differ from the recorded ones,
/// and when the record is `Merged` or `Earlier` and a directory stands
/// at `corpus.new`.
/// Recovery propagates errors from restoring `corpus.old` to `corpus/`.
fn recovered(root: &HeldDir) -> io::Result<()> {
    let (corpus, old, new) = (entry("corpus"), entry("corpus.old"), entry("corpus.new"));
    let recorded = pending(root)?;
    let (current, backup) = (root.directory(&corpus)?, root.directory(&old)?);
    let stale = root.directory(&new)?;
    let named = |dir: &Option<crate::store::SubDir>| dir.as_ref().map(|dir| dir.identity());
    let inode = |dir: &Option<crate::store::SubDir>| named(dir).map(|(_, inode)| inode);
    let (here, there, spare) = (inode(&current), inode(&backup), inode(&stale));
    let twice = |one: Option<u64>, other: Option<u64>| one.is_some() && one == other;
    if twice(here, there) || twice(here, spare) || twice(there, spare) {
        let found = match here {
            Some(kept) => Some(Swap::Kept {
                kept,
                backup: there.filter(|there| *there != kept).map(Backup::Filled),
            }),
            None => there.map(Swap::Original),
        };
        let admitted = recorded.is_none_or(|swap| swap.names(here, there));
        if let Some(found) = found.filter(|_| admitted) {
            pinned(root, recorded, found)?;
        }
        let reason = "two corpus names give one directory: every name is kept";
        return Err(io::Error::new(io::ErrorKind::InvalidData, reason));
    }
    if let Some(state) = recorded.and_then(|swap| swap.unresolved(here, there, spare)) {
        let reason = format!("{PENDING} stands and {state}: every corpus directory is kept");
        return Err(io::Error::new(io::ErrorKind::InvalidData, reason));
    }
    let Some(kept) = current.as_ref().or(backup.as_ref()) else {
        if let Some(spare) = spare {
            pinned(root, recorded, Swap::Original(spare))?;
            let reason = "the root holds corpus.new and no corpus: corpus.new is kept";
            return Err(io::Error::new(io::ErrorKind::InvalidData, reason));
        }
        root.create_dir(&corpus)?;
        return root.clear_staged(&entry(PENDING));
    };
    let (keeps, restored) = (kept.identity().1, current.is_none());
    let removal = backup.as_ref().filter(|_| !restored);
    let owed = removal.map(|removal| Backup::Emptied(removal.identity().1));
    let emptied = owed.is_some()
        && recorded
            == Some(Swap::Kept {
                kept: keeps,
                backup: owed,
            });
    let cleanup = Swap::Kept {
        kept: keeps,
        backup: match emptied {
            true => owed,
            false => removal.map(|removal| Backup::Filled(removal.identity().1)),
        },
    };
    let decided = match restored {
        true => Swap::Original(keeps),
        false => cleanup,
    };
    if let Err(unopened) = root.readable(kept) {
        pinned(root, recorded, decided)?;
        return Err(unopened);
    }
    if restored {
        pinned(root, recorded, decided)?;
        unmoved(root, &old, Some(kept.identity()))?;
        root.moved(&old, &corpus)?;
        unmoved(root, &corpus, Some(kept.identity()))?;
    }
    if recorded.is_some() || restored || removal.is_some() || stale.is_some() {
        match recorded == Some(cleanup) {
            true => root.sync()?,
            false => written(root, cleanup)?,
        }
        unmoved(root, &corpus, Some(kept.identity()))?;
        unmoved(root, &old, removal.map(|removal| removal.identity()))?;
        if let Some(stale) = &stale {
            root.remove_dir(&new, stale)?;
        }
        if let Some(removal) = removal {
            unmoved(root, &corpus, Some(kept.identity()))?;
            unbacked(root, keeps, removal, emptied)?;
        }
        settled_behind(root, Some(kept.identity()), None)?;
    } else if let Err(moved) = unmoved(root, &corpus, Some(kept.identity())) {
        written(root, Swap::Original(keeps))?;
        return Err(moved);
    }
    root.clear_staged(&entry(PENDING))
}

/// Returns the directory at `corpus`, held open, when `corpus.new` gives
/// `merged` and `corpus` another directory. Only a refused swap can cause
/// `replaced` to write `corpus.swap`.
///
/// # Errors
///
/// - If `corpus.new` is absent or names a directory other than `merged`:
///   `InvalidData` naming `corpus.new`. If the `corpus.new` lookup fails,
///   `replaced` uses the lookup error as the refusal. `replaced` then
///   reads `corpus` and attempts to record the merge if `corpus` names
///   `merged`.
/// - If both `corpus.new` and `corpus` name `merged`: `InvalidData`, and
///   `replaced` attempts to record the merge.
/// - If `corpus.new` names `merged` and `corpus` holds a non-directory
///   entry, `replaced` refuses the swap and attempts to record the merge.
/// - If `corpus.new` names `merged` and the read of `corpus` fails,
///   `replaced` returns the read error.
/// - If `corpus.new` names `merged` and `corpus` is absent: `NotFound`,
///   and `replaced` attempts to record the merge.
///
/// Recording writes `merged <inode>` only where `corpus.swap` holds no
/// record, and preserves existing records, including malformed records.
/// A failed read of `corpus` at the first refusal, or of `corpus.swap`,
/// leaves `corpus.swap` unchanged; the refusal retains its kind and
/// includes the read error. If a write fails where `corpus` is absent,
/// `replaced` returns the write error; at every other refusal, the
/// refusal retains its kind and includes the write error.
fn replaced(
    held: &crate::store::HeldDir,
    merged: &crate::store::NewDir,
) -> io::Result<crate::store::SubDir> {
    let (current, candidate) = (entry("corpus"), entry("corpus.new"));
    let install = Some(merged.identity());
    let named = |name| Ok::<_, io::Error>(held.directory(name)?.map(|dir| dir.identity()));
    let unrecorded = |refused: &io::Error| match pending(held) {
        Ok(standing) => Ok(standing.is_none()),
        Err(unread) => Err(failed_as_well(
            refused,
            &format!("the read of {PENDING}"),
            &unread,
        )),
    };
    let merged_alone = Swap::Merged(merged.identity().1);
    let with_record = |refused: io::Error| match unrecorded(&refused) {
        Ok(true) => beside(refused, written(held, merged_alone)),
        Ok(false) => refused,
        Err(combined) => combined,
    };
    let offered = named(&candidate);
    if !offered.as_ref().is_ok_and(|found| *found == install) {
        let refused = offered.err().unwrap_or_else(|| foreign("corpus.new"));
        return Err(match named(&current) {
            Ok(found) if found == install => with_record(refused),
            Ok(_) => refused,
            Err(unread) => failed_as_well(&refused, "the read of corpus", &unread),
        });
    }
    let original = match held.found(&current)? {
        crate::store::Found::Vacant => None,
        crate::store::Found::Directory(dir) => Some(dir),
        crate::store::Found::Other => {
            let refused = io::Error::new(io::ErrorKind::InvalidData, "corpus is no directory");
            return Err(with_record(refused));
        }
    };
    if original.as_ref().map(|dir| dir.identity()) == install {
        let reason = "corpus gives the directory the run made for its merge";
        let refused = io::Error::new(io::ErrorKind::InvalidData, reason);
        return Err(with_record(refused));
    }
    let Some(original) = original else {
        let reason = "the root holds no corpus for the swap to replace";
        let refused = io::Error::new(io::ErrorKind::NotFound, reason);
        if unrecorded(&refused)? {
            written(held, merged_alone)?;
        }
        return Err(refused);
    };
    Ok(original)
}

fn swapped(root: &Path, merged: &crate::store::NewDir) -> io::Result<()> {
    let (current, old, candidate) = (entry("corpus"), entry("corpus.old"), entry("corpus.new"));
    merged.sync_filesystem()?;
    let held = crate::store::HeldDir::open(root)?;
    let install = Some(merged.identity());
    let named = |name| Ok::<_, io::Error>(held.directory(name)?.map(|dir| dir.identity()));
    let original = replaced(&held, merged)?;
    let record = Swap::Full {
        merged: merged.identity().1,
        original: original.identity().1,
    };
    written(&held, record)?;
    let stood = Some(original.identity());
    let restored = Swap::Original(original.identity().1);
    let left = |failed: io::Error| match named(&current) {
        Ok(found) if found == stood => beside(failed, written(&held, restored)),
        _ => failed,
    };
    unmoved(&held, &current, stood)?;
    let offered = named(&candidate);
    if !offered.as_ref().is_ok_and(|found| *found == install) {
        let pin = written(&held, restored);
        if offered.is_ok() && pin.is_ok() {
            settled_behind(&held, stood, None)?;
        }
        let refused = offered.err().unwrap_or_else(|| foreign("corpus.new"));
        return Err(beside(refused, pin));
    }
    held.moved(&current, &old).map_err(left)?;
    unmoved(&held, &old, stood)?;
    let install_moved = match named(&candidate) {
        Ok(found) if found == install => held.moved(&candidate, &current),
        Ok(_) => Err(foreign("corpus.new")),
        Err(unread) => Err(unread),
    };
    if let Err(failed) = install_moved {
        unmoved(&held, &old, stood)?;
        if held.moved(&old, &current).is_err() {
            return Err(left(failed));
        }
        let pin = written(&held, restored);
        let later = unmoved(&held, &current, stood).and_then(|()| match &pin {
            Ok(()) => settled_behind(&held, stood, None),
            Err(_) => Ok(()),
        });
        return Err(rolled(failed, pin, later));
    }
    // The open handle keeps the inode of the directory read at `corpus`
    // from reuse, so `found` names that directory alone through the
    // exchange, the read of `corpus.old` and the move to `corpus.new`.
    let installed = held.directory(&current)?;
    let found = installed.as_ref().map(|dir| dir.identity());
    if found == stood {
        return Err(beside(foreign("corpus"), written(&held, restored)));
    }
    if found != install {
        if found.is_none() {
            let reason = "corpus is vacant behind the swap's second rename";
            return Err(io::Error::new(io::ErrorKind::InvalidData, reason));
        }
        unmoved(&held, &old, stood)?;
        held.exchanged(&current, &old).map_err(left)?;
        let pin = written(&held, restored);
        let later = unmoved(&held, &current, stood)
            .and_then(|()| unmoved(&held, &old, found))
            .and_then(|()| match held.moved(&old, &candidate) {
                Err(taken) if taken.kind() == io::ErrorKind::AlreadyExists => held.sync(),
                Ok(()) if pin.is_ok() => settled_behind(&held, stood, None),
                moved => moved,
            });
        return Err(rolled(foreign("corpus"), pin, later));
    }
    drop(installed);
    let kept = merged.identity().1;
    let backup = Some(Backup::Filled(original.identity().1));
    written(&held, Swap::Kept { kept, backup })?;
    unmoved(&held, &old, stood)?;
    unmoved(&held, &current, install)?;
    unbacked(&held, kept, &original, false)?;
    settled_behind(&held, install, None)
}

/// `unfilled` counts the entries in the held output directory of a merge
/// that exited 0. It returns the count when every entry is a regular file
/// and at least one exists, and otherwise the cause that keeps the output
/// from adoption.
fn unfilled(merged: &crate::store::NewDir) -> io::Result<Result<u64, String>> {
    Ok(match merged.regular_files()? {
        Some(files) if files > 0 => Ok(files),
        _ => Err("the merge left no regular file alone in corpus.new".to_owned()),
    })
}

/// For an adopted merge, `adopted` reports the count read ahead of the
/// swap, so the swap is the last step of an adoption that can fail. For
/// an unadopted merge, it discards the merge's directory and reports the
/// count of `corpus`.
fn adopted(
    root: &Path,
    merged: &crate::store::NewDir,
    counted: Result<u64, String>,
) -> io::Result<(Option<String>, u64)> {
    match counted {
        Ok(files) => swapped(root, merged).map(|()| (None, files)),
        Err(cause) => {
            discarded(root, merged)?;
            Ok((Some(cause), regular_files(&root.join("corpus"))?))
        }
    }
}

fn discarded(root: &Path, merged: &crate::store::NewDir) -> io::Result<()> {
    let new = root.join("corpus.new");
    if merged.named_by(&new)? {
        return merged.remove(&new);
    }
    if !present_host(&new)? {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "corpus.new names another directory than the one the run made for its merge",
    ))
}

/// `numbered` returns the canonical decimal `u64` names among `names` as
/// numbers in ascending order.
fn numbered(names: Vec<OsString>) -> Vec<u64> {
    let mut numbers = Vec::new();
    for name in names {
        let name = name.to_str().unwrap_or("");
        if let Some(number) = name.parse::<u64>().ok().filter(|n| n.to_string() == name) {
            numbers.push(number);
        }
    }
    numbers.sort_unstable();
    numbers
}

/// `pruned` keeps the highest-numbered run directories at or below
/// `number`, up to [`RUNS_KEPT`] directories in that range, and removes
/// the others in it. It returns the numbers of the run directories above
/// `number`, which stay.
///
/// # Errors
///
/// `pruned` removes nothing when `runs` holds more than
/// [`crate::scan_bound`] entries or `runs.found` returns an error during
/// the initial scan.
fn pruned(runs: &HeldDir, number: u64) -> io::Result<Vec<u64>> {
    let found = |number: u64| {
        let name = entry(&number.to_string());
        runs.found(&name).map(|found| (name, found))
    };
    let mut directories = Vec::new();
    for listed in numbered(runs.names_within(crate::scan_bound())?) {
        let directory = matches!(found(listed)?, (_, Found::Directory(_)));
        if directory && listed != number {
            directories.push(listed);
        }
    }
    let above = directories.split_off(directories.partition_point(|run| *run < number));
    let kept = directories.len().saturating_sub(RUNS_KEPT - 1);
    for number in &directories[..kept] {
        if let (name, Found::Directory(run)) = found(*number)? {
            runs.remove_dir(&name, &run)?;
        }
    }
    Ok(above)
}

fn unpruned(number: u64, above: &[u64]) -> Option<String> {
    let (first, last) = (above.first()?, above.last()?);
    let row = json!({
        "run": number,
        "unpruned": above.len(),
        "first": format!("runs/{first}"),
        "last": format!("runs/{last}"),
        "reason": "numbered above this run: fuzz.json was lost or is older than runs/",
    });
    Some(row.to_string())
}

/// `Closed` holds the members of a run's `run.json` that [`summary`]
/// reads. A record states its `merge` as an object or `null`.
#[derive(Deserialize)]
struct Closed {
    run: u64,
    ended: u64,
    ending: String,
    failed: u64,
    #[serde(deserialize_with = "Option::deserialize")]
    merge: Option<Adopted>,
    workers: Vec<Left>,
}

#[derive(Deserialize)]
struct Adopted {
    adopted: bool,
}

/// `Left` pairs a worker's failure key with its rerun result. A record
/// states each as text or `null`.
#[derive(Deserialize)]
struct Left {
    #[serde(deserialize_with = "Option::deserialize")]
    key: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    rerun: Option<String>,
}

fn summary(runs: &Path, number: u64) -> Value {
    let path = runs.join(number.to_string()).join("run.json");
    let closed = match crate::store::read_host(&path, RECORD_BOUND) {
        Ok(None) => return json!({"run": number, "record": "absent"}),
        Ok(Some(bytes)) => {
            serde_json::from_slice::<Closed>(&bytes).map_err(|error| error.to_string())
        }
        Err(error) => Err(error.to_string()),
    };
    let closed = match closed {
        Ok(closed) if closed.run == number => closed,
        Ok(closed) => {
            let reason = format!("the record names run {}", closed.run);
            return json!({"run": number, "record": "unread", "reason": reason});
        }
        Err(reason) => return json!({"run": number, "record": "unread", "reason": reason}),
    };
    let mut keys: BTreeMap<String, (u64, Option<String>)> = BTreeMap::new();
    for left in closed.workers {
        let Some(key) = left.key else { continue };
        let (failures, rerun) = keys.entry(key).or_default();
        *failures = failures.saturating_add(1);
        if rerun.is_none() {
            *rerun = left.rerun;
        }
    }
    let keys: serde_json::Map<String, Value> = keys
        .into_iter()
        .map(|(key, (failures, rerun))| (key, json!({"failures": failures, "rerun": rerun})))
        .collect();
    json!({
        "run": number,
        "ended": closed.ended,
        "ending": closed.ending,
        "failed": closed.failed,
        "merge": closed.merge.map(|merge| merge.adopted),
        "keys": keys,
    })
}

/// The record `fuzz.json` holds under `root`, or `None` without the file.
///
/// # Errors
///
/// [`Error::Unreadable`] for a file that cannot be read or holds more
/// than [`RECORD_BOUND`] bytes, and
/// [`Error::Held`] when record parsing fails.
fn read(root: &Path) -> Result<Option<Record>, Error> {
    decoded(crate::store::read_host(
        &root.join("fuzz.json"),
        RECORD_BOUND,
    )?)
}

/// `decoded` returns the `fuzz.json` record encoded in `bytes`, or `None`
/// if the file is absent.
///
/// # Errors
///
/// [`Error::Held`] when record parsing fails.
/// `decoded` requires `last.build` to parse as a [`Digest`] and returns
/// [`Error::Held`] for other text.
fn decoded(bytes: Option<Vec<u8>>) -> Result<Option<Record>, Error> {
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    let record: Record = serde_json::from_slice(&bytes)
        .map_err(|error| Error::Held(format!("fuzz.json: {error}")))?;
    let build = record.last.as_ref().map(|last| last.build.as_str());
    if build.is_some_and(|build| Digest::parse(build).is_none()) {
        return Err(Error::Held(
            "fuzz.json: the last run's build is no SHA-256 digest".into(),
        ));
    }
    if let Some(last) = &record.last {
        if last.run.checked_add(1) != Some(record.next) {
            return Err(Error::Held(
                "fuzz.json: the last run's number is not one below the next".into(),
            ));
        }
        let canonical = |number: &str| {
            let parsed = number.parse::<u64>();
            parsed.is_ok_and(|parsed| parsed.to_string() == number)
        };
        let named = |name: &String| {
            let worker = name.strip_prefix('w').is_some_and(canonical);
            worker || name == "merge" || *name == last.run.to_string()
        };
        let distinct: BTreeSet<&String> = last.refused.iter().collect();
        if !last.refused.iter().all(named) || distinct.len() != last.refused.len() {
            return Err(Error::Held(
                "fuzz.json: last.refused holds a name that is no `wK`, `merge` or the run's \
                 number, or holds one twice"
                    .into(),
            ));
        }
    }
    Ok(Some(record))
}

fn store(root: &crate::store::HeldDir, record: &Record) -> io::Result<()> {
    let bytes = serde_json::to_vec(record).expect("the record encodes");
    root.replace(&entry("fuzz.json"), &bytes)
}

fn tail_of(opened: &crate::store::Opened) -> io::Result<Vec<u8>> {
    let start = opened.len().saturating_sub(TAIL);
    let length = usize::try_from(opened.len() - start).map_err(io::Error::other)?;
    let mut bytes = vec![0; length];
    opened.read_exact_at(&mut bytes, start)?;
    Ok(bytes)
}

/// `opening` decodes up to `bound` bytes from the start of `log` as UTF-8,
/// replacing invalid sequences with U+FFFD.
fn opening(log: &crate::store::Opened, bound: u64) -> io::Result<String> {
    let mut start = vec![0; log.len().min(bound) as usize];
    log.read_exact_at(&mut start, 0)?;
    Ok(String::from_utf8_lossy(&start).into_owned())
}

/// Whether the first [`START`] bytes of the file `log` hold [`COUNTERS`].
fn reports_counters(log: &crate::store::Opened) -> io::Result<bool> {
    Ok(opening(log, START)?.contains(COUNTERS))
}

/// A gate failure before worker startup holds the run.
fn unstarted(log: &crate::store::Opened, named: &Path, ended: &Ended) -> io::Result<Option<Error>> {
    let code = ended.status.and_then(|status| status.code());
    if !crate::exit::gate_code(code) {
        return Ok(None);
    }
    let text = opening(log, START)?;
    let line = text.lines().next().unwrap_or_default();
    Ok(crate::exit::gate_failed(code, line).then(|| {
        Error::Held(format!(
            "the gate failed before it started the worker; {} reads: {line}",
            named.display()
        ))
    }))
}

/// How the process of `ended` ended, as a refusal states it: its status,
/// a bound the run killed its pen at, and an out-of-memory kill the pen
/// counted.
fn ended_with(ended: &Ended) -> String {
    let status = ended
        .status
        .map_or("no status".into(), |status| status.to_string());
    let killed = ended.killed.map_or(String::new(), |bound| {
        format!("; the run killed its pen at the {bound} bound")
    });
    let memory = if ended.out_of_memory {
        "; the pen counted an out-of-memory kill"
    } else {
        ""
    };
    format!("{status}{killed}{memory}")
}

/// The refusal of a control worker that ended as `ended` and whose
/// output `log` [`reports_counters`] found no line in. It states how the
/// worker ended ([`ended_with`]).
fn uncounted(log: &Path, ended: &Ended) -> Error {
    Error::Rejected(format!(
        "the first {START} bytes of the control worker's output {} hold no `{COUNTERS}` line, \
         which a worker built with libFuzzer's coverage counters prints at its start; the \
         worker ended with {}",
        log.display(),
        ended_with(ended)
    ))
}

/// The hold of a process whose output `log` did not open again behind its
/// end, with the open's error. The process is reaped and its pen is empty
/// by then, so the hold states how it ended ([`ended_with`]) and whether
/// the run's stop reached it: no later read recovers either.
fn unopened(log: &Path, ended: &Ended, error: &crate::store::Unreadable) -> Error {
    let stopped = if ended.stopped {
        "; the run's stop reached it"
    } else {
        ""
    };
    Error::Held(format!(
        "the output {} did not open again behind its process: {error}; the process ended with \
         {}{stopped}",
        log.display(),
        ended_with(ended)
    ))
}

/// The ending of a run that starts no fuzz worker: [`MISSED`] for a
/// missed control, whatever `stop` holds, else the cause `stop` names.
/// `None` for a caught control with no stop, after which the workers
/// start.
///
/// # Errors
///
/// [`Error::Held`] for an interrupted control with no stop, a pair
/// [`Session::controlled`] never returns.
fn ending(control: &Control, stop: Option<&'static str>) -> Result<Option<&'static str>, Error> {
    match (control, stop) {
        (Control::Missed, _) => Ok(Some(MISSED)),
        (Control::Caught, None) => Ok(None),
        (Control::Caught | Control::Interrupted, Some(stop)) => Ok(Some(stop)),
        (Control::Interrupted, None) => Err(Error::Held(
            "the control was interrupted with no stop set".into(),
        )),
    }
}

/// The last counts line of the `campaign` target among the last [`TAIL`]
/// bytes of the file `log`.
fn counts(log: &crate::store::Opened) -> Option<String> {
    String::from_utf8_lossy(&tail_of(log).ok()?)
        .lines()
        .rev()
        .find(|line| line.starts_with(COUNTS))
        .map(str::to_owned)
}

fn attempts(log: &crate::store::Opened) -> Option<u64> {
    let tail = tail_of(log).ok()?;
    String::from_utf8_lossy(&tail)
        .lines()
        .rev()
        .find_map(|line| {
            let count = line.split_once("MERGE-OUTER: successful in ")?.1;
            count.split(' ').next()?.parse().ok()
        })
}

/// The worker's `--fuzz` form for `target` with artifact directory
/// `artifacts` and the libFuzzer arguments `libfuzzer`.
fn form(
    target: &str,
    artifacts: &Path,
    libfuzzer: impl IntoIterator<Item = OsString>,
) -> Vec<OsString> {
    let ours = ["--fuzz", target, "--artifacts"].map(OsString::from);
    ours.into_iter()
        .chain([artifacts.into(), "--".into()])
        .chain(libfuzzer)
        .collect()
}

/// The `--fuzz` form of a `campaign` worker or merge: [`LIMITS`], the
/// `-rss_limit_mb` [`rss_limit_mb`] derives from `memory`, the pen's
/// memory limit in bytes, and the artifact prefix of `artifacts`, then
/// the arguments `libfuzzer`.
fn bounded(
    artifacts: &Path,
    memory: u64,
    libfuzzer: impl IntoIterator<Item = OsString>,
) -> Vec<OsString> {
    let rss = format!("-rss_limit_mb={}", rss_limit_mb(memory)).into();
    let prefix = format!("-artifact_prefix={}/", artifacts.display()).into();
    let limits = LIMITS.map(OsString::from).into_iter().chain([rss, prefix]);
    form("campaign", artifacts, limits.chain(libfuzzer))
}

/// Probes whether the worker accepts `-merge=1`. `-help=1` makes libFuzzer
/// exit 0 before merge processing begins.
///
/// # Errors
///
/// `merging` returns [`Error::Rejected`] with a corpus merge diagnostic if
/// the probe terminates unsuccessfully, and [`Error::Held`] if it cannot
/// run, outlives [`SEEDS_WAIT`], or prints past the archive's output bound
/// on either stream.
fn merging(worker: &Worker, root: &Path, memory: u64) -> Result<(), Error> {
    let libfuzzer = [
        "-merge=1".into(),
        format!("-merge_control_file={}/merge.txt", root.display()).into(),
        "-help=1".into(),
    ];
    let mut command = archived(&worker.program, &worker.environment);
    command.args(bounded(root, memory, libfuzzer));
    crate::archive::output(command, Some(root), SEEDS_WAIT)
        .map(drop)
        .map_err(|failure| match failure {
            crate::archive::Unsuccessful::Ended(_) => Error::Rejected(format!(
                "the archived worker refuses a corpus merge, which every run ends with: {failure}"
            )),
            crate::archive::Unsuccessful::Failed(_) => {
                Error::Held(format!("the worker's corpus merge probe: {failure}"))
            }
        })
}

/// # Errors
///
/// [`Error::Held`] for a corpus past [`crate::scan_bound`] files, a failed
/// listing of the corpus and a root that holds a failure past its
/// [`super::KEYS`] keys, which keeps every failure file and run directory.
/// When `record.alarm` is set, `opened` returns [`Error::Held`] to
/// preserve the missed control's evidence in `control/`.
fn opened<'a>(
    plan: &'a Plan,
    worker: &'a Worker,
    limits: Limits,
    claimed: &'a crate::store::PrivateDir,
) -> Result<Session<'a>, Error> {
    let root = claimed.dir();
    if worker.provenance.revision.as_str().len() > intake::REVISION {
        return Err(Error::Rejected(format!(
            "the archive's revision holds more than {} bytes, the most a finding's record \
             takes",
            intake::REVISION
        )));
    }
    recovered(root).map_err(held)?;
    intake::restored(root)?;
    let before = regular_files(&plan.root.join("corpus")).map_err(held)?;
    let bound = crate::scan_bound() as u64;
    if before > bound {
        return Err(Error::Held(format!(
            "the corpus holds {before} files, past the {bound} a run starts from; merge it by \
             hand first"
        )));
    }
    let stored = root.read(&entry("fuzz.json"), RECORD_BOUND)?;
    let mut record = decoded(stored)?.unwrap_or_default();
    intake::repaired(root, &mut record.keys)?;
    store(root, &record).map_err(held)?;
    if record.alarm {
        return Err(Error::Held(
            "the root's planted control was missed; keep the root as the record, with the \
             miss under control/, and start a new root with its corpus"
                .into(),
        ));
    }
    if record.keys.contains_key(super::OTHER) {
        let unfiled = intake::unfiled(root)?;
        let unfiled = match unfiled.is_empty() {
            true => String::new(),
            false => format!(
                "; directories that still hold failure files: {}",
                unfiled.join(", ")
            ),
        };
        return Err(Error::Held(format!(
            "the root holds a failure past its {} keys; keep it as the record and start a \
             new root with its corpus{unfiled}",
            super::KEYS
        )));
    }
    Ok(Session {
        plan,
        worker,
        root,
        number: record.next,
        directory: plan.root.join("runs").join(record.next.to_string()),
        filing: Mutex::new(Filing {
            record,
            storing: BTreeSet::new(),
            refused: BTreeSet::new(),
            charged: BTreeSet::new(),
        }),
        stored: Condvar::new(),
        discarding: Mutex::new(intake::Discards::default()),
        before: AtomicU64::new(before),
        started: AtomicU64::new(seconds_now()),
        bounds: BOUNDS,
        limits,
        stop: OnceLock::new(),
        failed: AtomicU64::new(0),
        next: AtomicU64::new(plan.workers),
        run: OnceLock::new(),
    })
}

impl Session<'_> {
    fn made(&self, name: &str) -> Result<crate::store::NewDir, Error> {
        let run = self.run.get();
        let run = run.ok_or_else(|| Error::Held("the run has no directory".into()))?;
        let entry = crate::store::Name::new(name)
            .ok_or_else(|| Error::Held(format!("{name} is no file name")))?;
        run.create_dir(&entry).map_err(held)
    }

    /// Files what a killed run left, with reruns in `pen` when one is
    /// given, then takes the run's number: stores the advanced number
    /// with this run and its build, creates the run's directory, prunes
    /// the run directories and writes its seeds. The intake precedes the
    /// pruning, and the number is stored before its directory exists, so
    /// a run killed after this point keeps its number to itself.
    ///
    /// # Errors
    ///
    /// `advance` checks `runs/` before storing the number and checks
    /// `runs/N` before pruning and again after creating
    /// `seeds`, even if pruning or seed creation fails. `advance`
    /// records the run number as refused if either checked path resolves
    /// to a directory different from the corresponding held directory.
    fn advance(&self, pen: Option<(&Arc<Pen>, &Slot)>) -> Result<(), Error> {
        self.leftover(pen)?;
        let corpus = regular_files(&self.plan.root.join("corpus")).map_err(held)?;
        self.before.store(corpus, Ordering::Relaxed);
        let number = self.number.to_string();
        let looked = intake::made(self.root, "runs").and_then(|runs| {
            let root = HeldDir::open(&self.plan.root).map_err(held)?;
            intake::still(&root, OsStr::new("runs"), &runs, || {
                "the root's path gives another runs than the directory the start opened".into()
            })?;
            match intake::directory(&runs, OsStr::new(&number))? {
                None => Ok(runs),
                Some(_) => Err(Error::Held(format!(
                    "an entry stands at runs/{number}, which this start stored as refused"
                ))),
            }
        });
        let refused = Vec::from_iter(looked.as_ref().err().map(|_| number.clone()));
        let mut filing = self.filing.lock().expect("no thread panics holding it");
        let record = &mut filing.record;
        record.next = self
            .number
            .checked_add(1)
            .ok_or_else(|| Error::Held("fuzz.json holds the last run number".into()))?;
        record.last = Some(Last {
            run: self.number,
            build: self.worker.build.clone(),
            refused,
        });
        store(self.root, record).map_err(held)?;
        drop(filing);
        let runs = looked?;
        let refusing = |refusal| self.refusing(number.clone(), refusal);
        let run = runs.new_dir(&entry(&number));
        let run = run.map_err(|error| refusing(held(error)))?;
        if self.run.set(run).is_err() {
            return Err(Error::Held("the run already has its directory".into()));
        }
        let standing = || {
            let run = HeldDir::open(&self.directory).map_err(|error| {
                refusing(Error::Held(format!(
                    "runs/{number} by the root's path: {error}"
                )))
            })?;
            self.standing_run(&run)
        };
        standing()?;
        let above = pruned(&runs, self.number).map_err(held);
        let seeded = above.and_then(|above| self.made("seeds").map(|_| above));
        let above = match (seeded, standing()) {
            (seeded, Ok(())) => seeded?,
            (Ok(_), Err(refusal)) => return Err(refusal),
            (Err(failed), Err(refusal)) => {
                return Err(Error::Held(format!("{failed}; {refusal}")));
            }
        };
        if let Some(line) = unpruned(self.number, &above) {
            crate::output::line(line);
        }
        let seeds = self.directory.join("seeds");
        let mut command = archived(&self.worker.program, &self.worker.environment);
        command.arg("--seeds").arg("campaign").arg(&seeds);
        crate::archive::output(command, Some(&self.directory), SEEDS_WAIT)
            .map_err(|failure| Error::Held(format!("the worker's seeds: {failure}")))?;
        self.started.store(seconds_now(), Ordering::Relaxed);
        Ok(())
    }

    /// Takes a pending SIGINT or SIGTERM, waiting up to `wait`, and sets
    /// `stop` when one came or the wait failed. The calling thread must
    /// block both signals, as [`crate::sys::block_interruptions`] does.
    fn interrupted(&self, wait: Duration) -> Result<(), Error> {
        let taken = crate::sys::interruption(wait);
        if !matches!(taken, Ok(None)) {
            let _ = self.stop.set("signal");
        }
        taken.map(drop).map_err(held)
    }

    /// The run of the failures this run's processes leave.
    fn origin(&self) -> Origin<'_> {
        Origin {
            run: self.number,
            build: &self.worker.build,
            provenance: Some(&self.worker.provenance),
        }
    }

    fn refusing(&self, name: String, refusal: Error) -> Error {
        let mut filing = self.filing.lock().expect("no thread panics holding it");
        let record = &mut filing.record;
        let last = record.last.as_mut();
        if let Some(last) =
            last.filter(|last| last.run == self.number && !last.refused.contains(&name))
        {
            last.refused.push(name);
        }
        match store(self.root, record) {
            Ok(()) => refusal,
            Err(unstored) => Error::Held(format!(
                "{refusal}; fuzz.json did not take the refusal: {unstored}"
            )),
        }
    }

    /// For `Unhanded::Another`, a `last` record with `last.run == self.number`
    /// gains `name` in `last.refused` only if the list lacks `name`.
    fn unhanded(&self, name: String, unhanded: Unhanded) -> Error {
        match unhanded {
            Unhanded::Another(refusal) => self.refusing(name, refusal),
            Unhanded::Fault(fault) => fault,
        }
    }

    /// Runs `work` for thread `index` in a new pen under `cgroup` and
    /// removes the pen.
    fn penned<T>(
        &self,
        index: usize,
        cgroup: &Root,
        slot: &Slot,
        work: &(impl Fn(usize, &Arc<Pen>, &Slot) -> Result<T, Error> + Sync),
    ) -> Result<T, Error> {
        let pen = Arc::new(Pen::create(cgroup, index, self.limits).map_err(held)?);
        let done = work(index, &pen, slot);
        let removed = Arc::into_inner(pen)
            .expect("the thread holds the last reference to its pen")
            .remove()
            .map_err(held);
        done.and_then(|done| removed.map(|()| done))
    }

    /// Starts `job`'s worker behind the gate inside `pen`, places it in
    /// `slot` for the monitor and waits for it to exit. The slot lock is
    /// held for each poll alone, and the worker leaves the slot once it is
    /// reaped, so the monitor signals the worker itself and never a later
    /// process with its ID. A stop that has come by the call's start
    /// returns `None` with nothing created. One that comes before the go
    /// byte withholds the byte, so the gate ends without starting the
    /// job's process, and the call returns `None` once the gate is reaped.
    /// The pen's out-of-memory count is read at every process's end, so a
    /// kill belongs to the process it ended.
    ///
    /// # Errors
    ///
    /// `waited` returns [`Error::Held`] if output file or gate creation
    /// fails, the pen refuses the gate, the pen cannot be emptied or
    /// read, the output does not open again behind the process's end
    /// ([`unopened`], which states that end), or a released gate fails
    /// before worker startup ([`unstarted`]). The gate failure takes
    /// precedence over the stop recorded in `stopped`.
    fn waited(
        &self,
        pen: &Arc<Pen>,
        job: &Job,
        slot: &Slot,
    ) -> Result<Option<(Ended, crate::store::Opened)>, Error> {
        const WAIT: Duration = Duration::from_millis(10);
        if self.stop.get().is_some() {
            return Ok(None);
        }
        let named = job.log.file_name().and_then(|name| name.to_str());
        let named = named
            .and_then(crate::store::Name::new)
            .ok_or_else(|| Error::Held(format!("{} names no output file", job.log.display())))?;
        let log = job.beside.create(&named).map_err(held)?;
        let (gate, worker) = (self.worker.gate.as_os_str(), &self.worker);
        let mut command = gated(gate, &worker.program, &worker.environment);
        command
            .args(&job.arguments)
            .stdin(Stdio::piped())
            .stdout(log.stream().map_err(held)?)
            .stderr(log.stream().map_err(held)?);
        let started = job.beside.spawn_leader(command);
        let mut child = started.map_err(|unstarted| held(unstarted.retained()))?;
        if let Err(error) = pen.admit(&child) {
            end(&child);
            let _ = child.wait();
            return Err(held(error));
        }
        let mut go = child.stdin.take().expect("the gate's stdin is piped");
        *slot.lock().expect("the slot lock is clean") = Some(Running {
            child,
            pen: Arc::clone(pen),
            log: log.duplicate().map_err(held)?,
            limit: job.limit,
            killed: None,
            stopped: false,
        });
        // Creating the output file and starting the gate take long enough
        // for a stop to come, so the byte is sent only while none has.
        let released = self.stop.get().is_none();
        if released {
            let _ = go.write_all(b"G");
        }
        drop(go);
        let (status, killed, stopped) = loop {
            let mut held_slot = slot.lock().expect("the slot lock is clean");
            let running = held_slot.as_mut().expect("the worker is in its slot");
            let exited = running.child.try_wait();
            if !matches!(exited, Ok(None)) {
                let ended = (exited.ok().flatten(), running.killed, running.stopped);
                *held_slot = None;
                break ended;
            }
            drop(held_slot);
            std::thread::sleep(WAIT);
        };
        pen.empty().map_err(held)?;
        let mut ended = Ended {
            status,
            killed,
            out_of_memory: pen.out_of_memory().map_err(held)?,
            counts: None,
            output: job
                .log
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
            stopped,
            filed: None,
        };
        let reopened = log.reopened();
        let output = reopened.map_err(|error| unopened(&job.log, &ended, &error))?;
        ended.counts = counts(&output);
        // An unreleased gate can report the same exit status as a failed
        // gate.
        if !released {
            return Ok(None);
        }
        match unstarted(&output, &job.log, &ended).map_err(held)? {
            Some(refusal) => Err(refusal),
            None => Ok(Some((ended, output))),
        }
    }

    /// Runs `work` on `threads` threads, each in its own pen under
    /// `cgroup`, and returns what each returned, in order. Until every
    /// thread has ended the monitor takes SIGINT and SIGTERM, sends
    /// SIGTERM to each running process once a stop came, and kills the
    /// pen of a process past its limit or past [`Bounds::output`].
    ///
    /// # Errors
    ///
    /// A thread the host does not start, a failed signal wait, or else the
    /// first thread's failure; each stops the run.
    fn watched<T: Send>(
        &self,
        cgroup: &Root,
        threads: u64,
        work: impl Fn(usize, &Arc<Pen>, &Slot) -> Result<T, Error> + Sync,
    ) -> Result<Vec<T>, Error> {
        let mut failed = self.interrupted(Duration::ZERO).err();
        let slots: Vec<Slot> = (0..threads).map(|_| Mutex::new(None)).collect();
        let work = &work;
        let mut ended = Vec::new();
        std::thread::scope(|scope| {
            let mut threads = Vec::new();
            for (index, slot) in slots.iter().enumerate() {
                let started = std::thread::Builder::new().spawn_scoped(scope, move || {
                    let ended = self.penned(index, cgroup, slot, work);
                    if ended.is_err() {
                        let _ = self.stop.set("failure");
                    }
                    ended
                });
                match started {
                    Ok(thread) => threads.push(thread),
                    Err(error) => {
                        failed.get_or_insert(Error::Held(format!(
                            "a fuzz thread did not start: {error}"
                        )));
                        let _ = self.stop.set("failure");
                        break;
                    }
                }
            }
            while threads.iter().any(|thread| !thread.is_finished()) {
                if let Err(error) = self.interrupted(POLL) {
                    failed.get_or_insert(error);
                    // A failed wait returns at once.
                    std::thread::sleep(POLL);
                }
                let stop = self.stop.get().is_some();
                for slot in &slots {
                    let mut slot = slot.lock().expect("the slot lock is clean");
                    let Some(running) = slot.as_mut() else {
                        continue;
                    };
                    let now = Instant::now();
                    if stop && !running.stopped && running.killed.is_none() {
                        running.limit = running.limit.min(now + self.bounds.grace);
                        let sent = crate::sys::terminate_child(&mut running.child);
                        running.stopped = !matches!(sent, Ok(false));
                    }
                    let output = running.log.written().ok().flatten().unwrap_or(u64::MAX);
                    if let Some(bound) = self.bounds.passed(now, running.limit, output) {
                        // The kill repeats on each pass until the thread
                        // reaps the worker, so a failed kill is tried
                        // again.
                        if !matches!(crate::sys::exited(running.child.id()), Ok(true)) {
                            running.killed.get_or_insert(bound);
                        }
                        if running.pen.kill().is_err() {
                            end(&running.child);
                        }
                    }
                }
            }
            for thread in threads {
                match thread.join().expect("a fuzz thread returns") {
                    Ok(one) => ended.push(one),
                    Err(error) => {
                        failed.get_or_insert(error);
                    }
                }
            }
        });
        let settled = self.settled();
        failed.or(settled.err()).map_or(Ok(ended), Err)
    }

    /// Runs the planted control: empties `control/`, runs the `planted`
    /// target on the run's `upload` seed, and files its failure with
    /// `control/` as the base, so the root's findings stay as they are.
    /// A stop already set, or a signal already pending, at the call's
    /// start leaves the last control's `control/` in place. A stop that
    /// comes after that check and before the worker's process starts is
    /// [`Control::Interrupted`] with `control/` holding what this call
    /// created by then. A control that ran to its end is counted by
    /// [`Session::judged`], whatever stop came after it; one a stop
    /// ended, or whose rerun a stop cut, is [`Control::Interrupted`]. A
    /// worker the run killed at its time or output bound is missed
    /// whatever it kept, and intake files its failure under `control/` as
    /// it files any other.
    ///
    /// # Errors
    ///
    /// [`Error::Rejected`], with the counts unchanged, for a control
    /// worker that ran to its end, passing or failing, and whose output
    /// holds no [`COUNTERS`] line in its first [`START`] bytes.
    /// [`Error::Held`] for a failed signal wait, a
    /// failed removal or write under `control/` and an output file that
    /// cannot be read.
    /// Each error of [`Session::watched`], [`Session::waited`],
    /// [`Session::intake`] and [`Session::judged`].
    fn controlled(&self, cgroup: &Root) -> Result<Control, Error> {
        enum Worked {
            Stopped,
            Passed,
            /// The failure as intake filed it, and whether the run killed
            /// the worker at a bound.
            Failed(Filed, bool),
        }
        self.interrupted(Duration::ZERO)?;
        if self.stop.get().is_some() {
            return Ok(Control::Interrupted);
        }
        let base = self.plan.root.join("control");
        let artifacts = base.join("w");
        let control = self
            .root
            .remove_tree(&entry("control"))
            .and_then(|()| self.root.make_dir(&entry("control")))
            .map_err(held)?;
        let made = control.new_dir(&entry("w")).map_err(held)?;
        let seed = self.directory.join("seeds/upload.input");
        let job = Job {
            arguments: form("planted", &artifacts, [seed.into()]),
            log: base.join("w.stderr"),
            beside: &control,
            artifacts: &made,
            limit: Instant::now() + RERUN,
        };
        let worked = self.watched(cgroup, 1, |_, pen, slot| {
            let Some((ended, log)) = self.waited(pen, &job, slot)? else {
                return Ok(Worked::Stopped);
            };
            self.standing(&control)?;
            let failure = Failure::of("planted", &control, OsStr::new("w"), &job, &ended, &log)?
                .under(self.root, &["control"]);
            if ended.stopped {
                return Ok(Worked::Stopped);
            }
            if !reports_counters(&log).map_err(held)? {
                return Err(uncounted(&job.log, &ended));
            }
            if !ended.failed() {
                return Ok(Worked::Passed);
            }
            let base = Base {
                dir: &control,
                path: &base,
            };
            let filed = self.intake(&base, &self.origin(), &failure, Some((pen, slot)))?;
            Ok(Worked::Failed(filed, ended.killed.is_some()))
        })?;
        match worked.into_iter().next() {
            Some(Worked::Passed) => self.judged(&control, None),
            Some(Worked::Failed(filed, killed)) if !filed.cut => {
                self.judged(&control, (!killed).then_some(&filed))
            }
            Some(Worked::Stopped | Worked::Failed(..)) | None => Ok(Control::Interrupted),
        }
    }

    /// `standing` compares the root's `control` entry with `control`, the
    /// directory this run made, at the moment of the call.
    ///
    /// # Errors
    ///
    /// [`Error::Held`] when the name gives another entry or none, and for
    /// a failed status query.
    fn standing(&self, control: &crate::store::HeldDir) -> Result<(), Error> {
        Ok(intake::standing_under(self.root, &["control"], control)?)
    }

    /// Counts a control that ran to its end and stores the record:
    /// `filed` is its failure as intake filed it under `base`, `None`
    /// for a worker that exited 0 and for one the run killed at a bound.
    /// A control [`intake::caught`] accepts adds to the caught controls.
    /// Every other one adds to the missed controls and sets the alarm.
    /// Each count stays at `u64::MAX` once it is there.
    ///
    /// # Errors
    ///
    /// With the counts and the alarm unchanged, each error of
    /// [`Session::standing`] and of [`intake::caught`]. [`Error::Held`]
    /// for a failed write of `fuzz.json`.
    fn judged(
        &self,
        base: &crate::store::HeldDir,
        filed: Option<&Filed>,
    ) -> Result<Control, Error> {
        let caught = match filed {
            Some(filed) => intake::caught(base, filed)?,
            None => false,
        };
        if !caught {
            base.sync_filesystem().map_err(held)?;
        }
        self.standing(base)?;
        let mut filing = self.filing.lock().expect("no thread panics holding it");
        let record = &mut filing.record;
        let control = &mut record.control;
        if caught {
            control.caught = control.caught.saturating_add(1);
        } else {
            control.missed = control.missed.saturating_add(1);
            record.alarm = true;
        }
        store(self.root, record).map_err(held)?;
        Ok(if caught {
            Control::Caught
        } else {
            Control::Missed
        })
    }

    /// Runs the control, then the workers and the merge when
    /// [`ending`] names no ending for the control's result. Any other
    /// run starts no fuzz worker and no merge.
    ///
    /// # Errors
    ///
    /// As [`Session::controlled`], [`ending`] and [`Session::fuzzed`],
    /// and a corpus that cannot be counted.
    fn ran(&self, cgroup: &Root) -> Result<Ran, Error> {
        let control = self.controlled(cgroup)?;
        let Some(ending) = ending(&control, self.stop.get().copied())? else {
            return self.fuzzed(cgroup);
        };
        Ok(Ran {
            ending,
            workers: Vec::new(),
            after: regular_files(&self.plan.root.join("corpus")).map_err(held)?,
            merge: None,
        })
    }

    /// Thread `index`'s workers in `pen`: one worker, then a replacement
    /// for the time left after each worker that fails, until `deadline`
    /// or a stop. A failed worker counts when it ends and is then filed.
    /// A thread starts no worker once it reads that [`FAILED`] have
    /// failed, and the filing of the [`FAILED`]th stops the run, so its
    /// own rerun runs first; a worker already running or being started
    /// that fails before the stop counts too.
    fn worked(
        &self,
        index: usize,
        pen: &Arc<Pen>,
        slot: &Slot,
        deadline: Instant,
    ) -> Result<Vec<Ended>, Error> {
        let mut ended = Vec::new();
        let mut number = index as u64;
        let run = self.held_run()?;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let seconds = left.as_millis().div_ceil(1000);
            let spent = self.failed.load(Ordering::Relaxed) >= FAILED;
            if seconds == 0 || spent || self.stop.get().is_some() {
                break;
            }
            let name = format!("w{number}");
            let artifacts = self.directory.join(&name);
            let made = self.made(&name)?;
            let libfuzzer = [
                format!("-max_total_time={seconds}").into(),
                self.plan.root.join("corpus").into(),
                self.directory.join("seeds").into(),
            ];
            let job = Job {
                arguments: bounded(&artifacts, self.limits.memory, libfuzzer),
                log: self.directory.join(format!("w{number}.stderr")),
                beside: &run,
                artifacts: &made,
                limit: deadline + self.bounds.grace,
            };
            let Some((mut one, log)) = self.waited(pen, &job, slot)? else {
                break;
            };
            self.standing_run(&run)?;
            let run_number = self.number.to_string();
            let failure = Failure::of("campaign", &run, OsStr::new(&name), &job, &one, &log)
                .map_err(|unhanded| self.unhanded(name.clone(), unhanded))?
                .under(self.root, &["runs", &run_number]);
            let failed = one.failed();
            if failed {
                let count = self.failed.fetch_add(1, Ordering::Relaxed) + 1;
                let filed =
                    self.intake(&self.base(), &self.origin(), &failure, Some((pen, slot)))?;
                one.filed = Some(filed);
                if count >= FAILED {
                    let _ = self.stop.set("failed workers");
                }
            } else if one.stopped && intake::failing(&failure.artifacts, &BTreeSet::new())? {
                let filing = self.filing.lock().expect("no thread panics holding it");
                let full = filing.record.keys.contains_key(super::OTHER);
                drop(filing);
                if full {
                    let filed =
                        self.intake(&self.base(), &self.origin(), &failure, Some((pen, slot)))?;
                    one.filed = Some(filed);
                }
            }
            ended.push(one);
            if !failed {
                break;
            }
            number = self.next.fetch_add(1, Ordering::Relaxed);
        }
        Ok(ended)
    }

    /// Runs the workers under `cgroup` until the deadline or a stop, then
    /// the merge when the run reached its deadline.
    ///
    /// # Errors
    ///
    /// As [`Session::watched`] and [`Session::merged`], and a failed write
    /// or listing under the root.
    fn fuzzed(&self, cgroup: &Root) -> Result<Ran, Error> {
        let deadline = Instant::now() + Duration::from_secs(self.plan.seconds);
        let workers = self.watched(cgroup, self.plan.workers, |index, pen, slot| {
            self.worked(index, pen, slot, deadline)
        })?;
        let after = regular_files(&self.plan.root.join("corpus")).map_err(held)?;
        let merge = match self.stop.get() {
            Some(_) => None,
            None => self.merged(cgroup)?,
        };
        Ok(Ran {
            ending: self.stop.get().copied().unwrap_or("deadline"),
            workers: workers.into_iter().flatten().collect(),
            after,
            merge,
        })
    }

    /// Merges `corpus/` and the run's seeds into a new `corpus.new` in a
    /// pen under `cgroup`, and swaps it in when the merge, with no stop and
    /// no kill, exited 0 and wrote a file. Returns the merge's end with the cause of a merge
    /// the run left unadopted, or `None` once a stop came first.
    ///
    /// # Errors
    ///
    /// As [`Session::watched`], and a failed write, swap, removal or
    /// listing under the root. Any error counting the merge output holds
    /// the run.
    fn merged(&self, cgroup: &Root) -> Result<Option<Merged>, Error> {
        let root = &self.plan.root;
        let new = root.join("corpus.new");
        let artifacts = self.directory.join("merge");
        let merged = remove_tree(&new)
            .and_then(|()| crate::store::create_dir(&new))
            .map_err(held)?;
        let made = self.made("merge")?;
        let libfuzzer = [
            "-merge=1".into(),
            format!("-merge_control_file={}/merge.txt", self.directory.display()).into(),
            new.clone().into(),
            root.join("corpus").into(),
            self.directory.join("seeds").into(),
        ];
        let run = self.held_run()?;
        let job = Job {
            arguments: bounded(&artifacts, self.limits.memory, libfuzzer),
            log: self.directory.join("merge.stderr"),
            beside: &run,
            artifacts: &made,
            limit: Instant::now() + self.bounds.merge,
        };
        // A merge passes over an inner process a failing input ended, so
        // its artifact directory is filed whatever the merge's exit, once
        // for each failing input it holds.
        let ended = self.watched(cgroup, 1, |_, pen, slot| {
            let Some((mut ended, log)) = self.waited(pen, &job, slot)? else {
                return Ok(None);
            };
            self.standing_run(&run)?;
            let number = self.number.to_string();
            let failure = Failure::of("campaign", &run, OsStr::new("merge"), &job, &ended, &log)
                .map_err(|unhanded| self.unhanded("merge".into(), unhanded))?
                .under(self.root, &["runs", &number]);
            ended.filed = self.drained(&self.origin(), &failure, Some((pen, slot)))?;
            Ok(Some((ended, attempts(&log))))
        })?;
        let Some((ended, attempts)) = ended.into_iter().flatten().next() else {
            discarded(root, &merged).map_err(held)?;
            return Ok(None);
        };
        let counted = match (ended.killed, ended.status) {
            _ if self.stop.get().is_some() => Err("a stop came during the merge".to_owned()),
            (Some(bound), _) => Err(format!("the merge was killed at its {bound} bound")),
            (None, None) => Err("the wait for the merge failed".to_owned()),
            (None, Some(status)) if !status.success() => {
                Err(format!("the merge ended with {status}"))
            }
            (None, Some(_)) => unfilled(&merged).map_err(held)?,
        };
        let (cause, files) = adopted(root, &merged, counted).map_err(held)?;
        Ok(Some(Merged {
            ended,
            cause,
            files,
            attempts,
        }))
    }

    /// Writes `run.json` for `ran` and `finished`, the closing
    /// verification of the archive, then replaces `fuzz.json` with the
    /// count of consecutive unadopted merges. Returns the run's record.
    ///
    /// # Errors
    ///
    /// [`Error::Held`] for a failed write, and for a failed closing
    /// verification once both files are written.
    fn closed(self, ran: &Ran, finished: Result<(), String>) -> Result<Value, Error> {
        let filing = self.filing.into_inner();
        let mut record = filing.expect("no thread panics holding it").record;
        // A merge a stop ended says nothing of the corpus, so it leaves the
        // count of consecutive merges that kept the corpus as it was.
        match &ran.merge {
            Some(merged) if merged.cause.is_none() => record.failed_merges = 0,
            Some(_) if ran.ending == "deadline" => {
                record.failed_merges = record.failed_merges.saturating_add(1);
            }
            _ => {}
        }
        let workers: Vec<Value> = ran.workers.iter().map(Ended::value).collect();
        let value = json!({
            "run": self.number,
            "build": self.worker.build.as_str(),
            "started": self.started.into_inner(),
            "ended": seconds_now(),
            "seconds": self.plan.seconds,
            "ending": ran.ending,
            "workers": workers,
            "failed": self.failed.into_inner(),
            "corpus": {
                "before": self.before.into_inner(),
                "after": ran.after,
                "merged": ran.merge.as_ref().map(|merged| merged.files),
            },
            "merge": ran.merge.as_ref().map(|merged| {
                let mut value = merged.ended.value();
                value["adopted"] = merged.cause.is_none().into();
                value["cause"] = merged.cause.as_deref().into();
                value["attempts"] = merged.attempts.into();
                value
            }),
            "archive": finished.as_ref().err(),
        });
        let bytes = serde_json::to_vec(&value).expect("the run's record encodes");
        crate::store::replace_host(&self.directory.join("run.json"), &bytes)
            .and_then(|()| store(self.root, &record))
            .map_err(held)?;
        finished.map_err(Error::Held)?;
        Ok(value)
    }
}

/// Runs `campaign fuzz` for `plan` and returns the run's record.
///
/// # Errors
///
/// [`Error::Rejected`] for a root or archive path [`accepted`] refuses, a
/// root inside the archive or a cgroup root path custody refuses, before
/// the root is claimed, for a
/// root [`claim`] refuses, pens whose summed limits reach a limit of the
/// cgroup root or an ancestor, an archive that verification refuses, an
/// archive whose canonical path [`accepted`] refuses or that lies inside
/// the fuzz root, and an archive whose worker ends the [`merging`] probe
/// unsuccessfully;
/// [`Error::Store`] holding [`crate::store::Error::Busy`] while another
/// command holds the root or the cgroup root; [`Error::Held`] for a
/// failed signal block, a cgroup root that is no delegation with the cpu,
/// memory and pids controllers, an archive that fails verification for
/// another cause, a [`merging`] probe that returns
/// [`crate::archive::Unsuccessful::Failed`], each error of [`opened`] and
/// [`Session::advance`], a pen or worker that cannot start or be emptied,
/// a failed read of a pen's out-of-memory count, a process's output that
/// does not open again behind its end, which the hold states beside how
/// the process ended, a failed write or
/// listing under the root, and a failed closing verification. A run that
/// writes its records, whatever the exits of its workers and merge,
/// stores its closing verification in `run.json`. A control
/// worker without a counters line is the [`Error::Rejected`] of
/// [`Session::controlled`], or [`Error::Held`] when the closing
/// verification fails too: the run keeps its number, its seeds and a
/// `control/` that holds that worker's `w/` and `w.stderr`, and writes
/// no `run.json`. A control whose stored finding cannot be checked is
/// the error of [`Session::judged`], with the control counts unchanged.
/// A missed control is no error: once the run's records are written and
/// the closing verification passed, the record returned ends [`MISSED`],
/// for which the command exits 1.
pub(in crate::campaign) fn fuzz(plan: &Plan) -> Result<Value, Error> {
    accepted(&plan.root, &plan.archive)?;
    outside_archive(&plan.root, &plan.archive)?;
    crate::custody::Custody::check_root(&plan.cgroup)?;
    crate::sys::block_interruptions().map_err(held)?;
    let claimed = claim(&plan.root)?;
    let cgroup = pen::claim(&plan.cgroup)
        .map_err(held)?
        .ok_or(Error::Store(crate::store::Error::Busy))?;
    let limits = Limits {
        memory: plan.memory,
        processes: plan.processes,
    };
    fit(&cgroup, plan.workers, limits)?;
    let mut archive = crate::archive::Archive::load(&plan.archive).map_err(invalid)?;
    let (build, provenance) = (archive.pins().build, archive.record().provenance.clone());
    let approved = archive.verify().map_err(invalid)?;
    let template = approved.command();
    // While the worker stands at its name, it reads the archive's
    // canonical path as its own, and that path reaches the merge's shell
    // line: the merge's inner processes start at it.
    let executable = approved.executable();
    accepted(&plan.root, &executable)?;
    let root = crate::store::canonical_host(&plan.root).map_err(held)?;
    if executable.starts_with(root) {
        return Err(Error::Rejected(
            "the archive lies inside the fuzz root".into(),
        ));
    }
    let worker = Worker {
        program: approved.program(),
        environment: template
            .get_envs()
            .map(|(key, value)| (key.to_owned(), value.map(ToOwned::to_owned)))
            .collect(),
        gate: crate::store::canonical_host(Path::new("/proc/self/exe")).map_err(held)?,
        build,
        provenance,
    };
    merging(&worker, &plan.root, plan.memory)?;
    let session = opened(plan, &worker, limits, &claimed)?;
    let ran = session
        .watched(&cgroup, 1, |_, pen, slot| {
            session.advance(Some((pen, slot)))
        })
        .and_then(|_| session.ran(&cgroup));
    let finished = approved
        .finish()
        .map_err(|error| format!("the archive after the run: {}", error.0));
    match ran {
        Ok(ran) => session.closed(&ran, finished),
        Err(error) => Err(match finished {
            Ok(()) => error,
            Err(changed) => Error::Held(format!("{error}; {changed}")),
        }),
    }
}

/// The record `fuzz.json` holds for the fuzz root `root`, or `None` for a
/// root no run has written. The read takes no lock and leaves the root's
/// files as they are, so it reads a root while a run holds it.
/// The `runs` member contains one [`summary`] per selected run, up to
/// [`RUNS_KEPT`] entries.
///
/// # Errors
///
/// As [`read`]. Listing an existing `runs` directory can fail with
/// [`Error::Held`].
pub(in crate::campaign) fn status(root: &Path) -> Result<Option<Value>, Error> {
    let Some(record) = read(root)? else {
        return Ok(None);
    };
    let runs = root.join("runs");
    let mut numbers = match crate::store::subdirectories(&runs) {
        Ok(names) => numbered(names),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(held(error)),
    };
    let above = numbers.split_off(numbers.partition_point(|number| *number < record.next));
    let from = numbers.len().saturating_sub(RUNS_KEPT);
    let kept: Vec<Value> = numbers[from..]
        .iter()
        .map(|number| summary(&runs, *number))
        .collect();
    let mut value = serde_json::to_value(record).expect("the record encodes");
    value["runs"] = kept.into();
    if let (Some(first), Some(last)) = (above.first(), above.last()) {
        value["runs_from_next"] = json!({"count": above.len(), "first": first, "last": last});
    }
    Ok(Some(value))
}

#[cfg(test)]
#[path = "fuzz_tests.rs"]
mod tests;
