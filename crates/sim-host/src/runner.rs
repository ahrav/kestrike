//! `sim-host run`: the runner that sweeps one root per stint and keeps its
//! roots stored. The main thread owns the state and the children; the
//! store pass, the read of the store's documents and the build fetch run on
//! their own threads beside the sweep, and a stint waits on the document
//! read for at most its own short bound. A root is marked deleting, under
//! its lock and with `state.json` saved, before any of its files is
//! removed. The health record and the `stopped` record state the
//! assignment the runner works from and why: a stored copy that did not
//! load, or a copy the runner refused, stays named until the runner
//! accepts a copy, whatever the reads in between return.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::assignment::{Assignment, Document};
use crate::build::{self, Commit};
use crate::capture::Halt;
use crate::cgroup::Layout;
use crate::child::Child;
use crate::cli::Run;
use crate::health::{Health, Phase};
use crate::lines::Lines;
use crate::pass::{self, Output};
use crate::probe::{self, Pair, Verdict};
use crate::snapshot::{self, Observation};
use crate::state::{Confirmation, Retry, Root, State};
use crate::store::Bucket;
use crate::{cgroup, check, child, file, health, host, instance, lines, signal, state};

const POLL: Duration = Duration::from_millis(100);
const HEARTBEAT_MIN: Duration = Duration::from_secs(1);
const HEARTBEAT_MAX: Duration = Duration::from_secs(60);
const IDLE: Duration = Duration::from_secs(60);
const DOCS_WAIT: Duration = Duration::from_secs(15);
const FINAL_WAIT: Duration = Duration::from_secs(120);
/// The cap on [`record_period`].
const RECORD_MAX: Duration = Duration::from_secs(300);
const RECORD_RESERVE: Duration = Duration::from_secs(15);
const OBSERVE_WAIT: Duration = Duration::from_secs(60);
const FAILURES: u32 = 3;
const REPORT_MAX: u64 = 64 << 20;
const HELD_NAMES: usize = 8;

pub fn logs(state: &Path) -> PathBuf {
    state.join("logs")
}

/// The entries of `dir`. A step of the listing that fails fails the whole
/// listing, so a caller acts on every entry or on none.
fn entries(dir: &Path) -> std::io::Result<Vec<std::fs::DirEntry>> {
    std::fs::read_dir(dir)?.collect()
}

fn deadline(wait: Duration) -> Instant {
    let now = Instant::now();
    now.checked_add(wait)
        .expect("a wait of at most SECONDS_MAX seconds fits the monotonic clock")
}

const SWEEP_GRACE: Duration = Duration::from_secs(300);

fn sweep_limit(document: &Document) -> Duration {
    Duration::from_secs(document.stint.saturating_add(document.wall)).saturating_add(SWEEP_GRACE)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Usage {
    Absent,
    Value(u64),
    Unknown,
}

fn usage(group: &Path) -> Usage {
    match cgroup::usage_usec(group) {
        Ok(None) => Usage::Absent,
        Ok(Some(value)) => Usage::Value(value),
        Err(_) => Usage::Unknown,
    }
}

fn used(before: Usage, after: Usage) -> Option<u64> {
    match (before, after) {
        (Usage::Absent, Usage::Absent) => Some(0),
        (Usage::Absent, Usage::Value(after)) => Some(after),
        (Usage::Value(before), Usage::Value(after)) if after >= before => Some(after - before),
        _ => None,
    }
}

fn stop_deadlines(start: Instant) -> (Instant, Instant) {
    let until = start + FINAL_WAIT;
    (until - RECORD_RESERVE, until)
}

fn record_period(stint: Duration) -> Duration {
    (stint / 2).min(RECORD_MAX).saturating_sub(POLL)
}

/// The milliseconds a root with `retry` still waits at `now_ms` on the
/// boot `boot`, with the record to save in its place when it changes. A
/// retry of another boot, or one that waits longer than `stint_ms`, waits a
/// full `stint_ms` from `now_ms`, since the boot clock restarts at each
/// boot.
pub fn retry_wait(
    retry: Option<&Retry>,
    boot: &str,
    now_ms: u64,
    stint_ms: u64,
) -> (u64, Option<Retry>) {
    let Some(retry) = retry else {
        return (0, None);
    };
    let full = || {
        let rewrite = Retry {
            boot: boot.to_owned(),
            until_ms: now_ms.saturating_add(stint_ms),
        };
        (stint_ms, Some(rewrite))
    };
    if retry.boot != boot {
        return full();
    }
    match retry.until_ms.checked_sub(now_ms) {
        None | Some(0) => (0, None),
        Some(remaining) if remaining > stint_ms => full(),
        Some(remaining) => (remaining, None),
    }
}

#[derive(Debug, Default, Deserialize)]
struct Report {
    dispatch: Option<String>,
    refusals: Option<Vec<String>>,
    rejections: Option<Vec<String>>,
}

/// The last of the JSON reports in the file at `path`, read whole at most
/// [`REPORT_MAX`] bytes, or `None` when the file is absent, longer, empty,
/// or holds a document that does not parse.
fn report(path: &Path) -> Option<Report> {
    let bytes = file::read(path, REPORT_MAX).ok()??;
    let mut last = None;
    let values = serde_json::Deserializer::from_slice(&bytes).into_iter::<Report>();
    for value in values {
        last = Some(value.ok()?);
    }
    last
}

/// The text in `campaign`'s standard error when its report leaves refusals
/// out of the sample it prints.
pub const OMITTED_REFUSALS: &str = "omitted refusals:";

/// The key of `campaign confirm`'s report whose value names how its
/// dispatch ended.
pub const DISPATCH: &str = "dispatch";
/// The dispatch value of a confirm that a signal ended before its queue
/// settled; it settles nothing.
pub const INTERRUPTED: &str = "interrupted";
/// The dispatch value of a confirm that left no admitted job.
pub const QUEUE_EMPTY: &str = "queue_empty";

/// Whether `refusal` has the prefix and suffix of `campaign confirm`'s
/// backlog hold. It reads the text's shape only.
pub fn is_backlog_hold(refusal: &str) -> bool {
    refusal.starts_with("backlog holds ")
        && refusal.ends_with("; dispose findings or raise backlog")
}

fn backlog_only(report: Option<&Report>, stderr: Option<&str>) -> bool {
    let (
        Some(Report {
            refusals: Some(refusals),
            rejections: Some(rejections),
            ..
        }),
        Some(stderr),
    ) = (report, stderr)
    else {
        return false;
    };
    !refusals.is_empty()
        && rejections.is_empty()
        && !stderr.contains(OMITTED_REFUSALS)
        && refusals.iter().all(|refusal| is_backlog_hold(refusal))
}

/// `first` and `second` joined by `"; "`, or the one that is set.
fn both(first: Option<&str>, second: Option<&str>) -> Option<String> {
    match (first, second) {
        (Some(first), Some(second)) => Some(format!("{first}; {second}")),
        (first, second) => first.or(second).map(str::to_owned),
    }
}

fn refused(pair: &Pair, reason: &str) -> String {
    format!(
        "the profile probe of builds/{} refused the copy: {reason}",
        pair.build
    )
}

struct Confirming {
    child: Child,
    campaign: String,
}

struct Sample {
    stint: u64,
    cpu: u64,
    capacity: u64,
}

struct Fetching {
    commit: Commit,
    handle: JoinHandle<Result<(), String>>,
}

struct Probing {
    pair: Pair,
    handle: JoinHandle<Result<Verdict, String>>,
    stale: bool,
}

struct Passing {
    /// The pass reads build trees for input roots of this instance with
    /// `deleting == false`.
    builds: BTreeSet<String>,
    /// `left` contains the campaign keys of roots omitted from the pass
    /// input.
    left: BTreeSet<String>,
    handle: JoinHandle<Output>,
}

enum RootChoice {
    Ready(String),
    Blocked(String),
}

pub struct Runner {
    options: Run,
    bucket: Bucket,
    instance: String,
    layout: Layout,
    state: State,
    latest: Option<(Document, Commit)>,
    fetched: Option<Commit>,
    assignment: Option<Assignment>,
    /// Why the runner works from an earlier copy or from none: the stored
    /// copy did not load, `compose` refused the copy of the latest read, or
    /// that copy's profile probe gave no verdict. When `compose` accepts a
    /// copy, it sets `copy_error` to [`probe::UNPROBED`] or clears the
    /// field, so every health record written until then, the `stopped`
    /// record included, names the error.
    copy_error: Option<String>,
    /// The error of the last read of the store's documents. A read that
    /// parses clears it and leaves `copy_error` as it is.
    read_error: Option<String>,
    upload_errors: Vec<String>,
    fetch_error: Option<String>,
    cleanup_error: Option<String>,
    pass: Option<Passing>,
    docs: Option<JoinHandle<Result<(Document, Commit), String>>>,
    fetch: Option<Fetching>,
    fetch_after: Option<Instant>,
    fetch_waits: Option<(String, String)>,
    probed: BTreeMap<Pair, Verdict>,
    probe: Option<Probing>,
    /// The pair whose probe gave no verdict, and when its next probe may
    /// start.
    probe_after: Option<(Pair, Instant)>,
    adopted: bool,
    observed: Option<Result<Observation, String>>,
    confirmed_since: BTreeSet<String>,
    confirm: Option<Confirming>,
    confirm_after: BTreeMap<String, Instant>,
    lines: BTreeMap<String, Lines>,
    earlier_cursor: Option<String>,
    last_confirmed: Option<String>,
    confirm_exit_root: Option<String>,
    exits: BTreeMap<String, i32>,
    phase: Phase,
    reason: Option<String>,
    sample: Option<Sample>,
    /// When the running sweep passes [`sweep_limit`]; `None` between sweeps.
    sweep_due: Option<Instant>,
    health_written: Option<Instant>,
    record: Option<JoinHandle<Result<(), String>>>,
    record_started: Option<(Instant, Option<u64>)>,
    record_stored: Option<Option<u64>>,
    record_error: Option<String>,
}

pub fn run(options: Run) -> u8 {
    if let Err(error) = file::private_dir(&options.state) {
        eprintln!("sim-host run: {error}");
        return 2;
    }
    let lock_path = options.state.join("runner.lock");
    let _lock = match file::lock(&lock_path) {
        Ok(lock) => lock,
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
            eprintln!(
                "sim-host run: another runner holds {}",
                options.state.display()
            );
            return 2;
        }
        Err(error) => {
            eprintln!("sim-host run: {}: {error}", lock_path.display());
            return 2;
        }
    };
    let state_dir = options.state.clone();
    match start(options) {
        Ok((mut runner, _serving)) => runner.serve(),
        Err(error) => {
            eprintln!("sim-host run: {error}");
            let health = Health {
                format: Some(1),
                written: Some(host::now_s()),
                phase: Some(Phase::Blocked.name().to_owned()),
                reason: Some(error),
                ..Health::default()
            };
            if let Err(error) = health::save(&state_dir, &health) {
                eprintln!("sim-host run: {error}");
            }
            2
        }
    }
}

/// Returns the runner with the instance lock, which the caller holds while
/// the runner serves.
fn start(options: Run) -> Result<(Runner, std::os::unix::net::UnixDatagram), String> {
    for dir in [
        state::roots(&options.state),
        logs(&options.state),
        build::builds(&options.state),
        state::assignments(&options.state),
        snapshot::uploads(&options.state),
    ] {
        file::private_dir(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    }
    let (instance, service) = instance::identified()
        .map_err(|error| format!("{error}; the runner needs the EC2 instance id"))?;
    let serving = instance::lock(&instance, service)?;
    let state = state::load(&options.state)?;
    let unit = options
        .host
        .cgroup
        .clone()
        .map_or_else(cgroup::own, Ok)
        .map_err(|error| error.to_string())?;
    cgroup::real(&unit).map_err(|error| format!("the cgroup {}: {error}", unit.display()))?;
    let layout = cgroup::delegate(&unit)
        .map_err(|error| format!("the cgroup layout under {}: {error}", unit.display()))?;
    signal::install().map_err(|error| format!("signal handlers: {error}"))?;
    let runner = Runner {
        bucket: Bucket::new(&options.host.bucket),
        options,
        instance,
        layout,
        state,
        latest: None,
        fetched: None,
        assignment: None,
        copy_error: None,
        read_error: None,
        upload_errors: Vec::new(),
        fetch_error: None,
        cleanup_error: None,
        pass: None,
        docs: None,
        fetch: None,
        fetch_after: None,
        fetch_waits: None,
        probed: BTreeMap::new(),
        probe: None,
        probe_after: None,
        adopted: false,
        observed: None,
        confirmed_since: BTreeSet::new(),
        confirm: None,
        confirm_after: BTreeMap::new(),
        lines: BTreeMap::new(),
        earlier_cursor: None,
        last_confirmed: None,
        confirm_exit_root: None,
        exits: BTreeMap::new(),
        phase: Phase::Starting,
        reason: None,
        sample: None,
        sweep_due: None,
        health_written: None,
        record: None,
        record_started: None,
        record_stored: None,
        record_error: None,
    };
    Ok((runner, serving))
}

impl Runner {
    fn serve(&mut self) -> u8 {
        let mut outcome = self.restore_assignment();
        let after = deadline(self.restart_wait());
        for (campaign, root) in &self.state.roots {
            if root.instance == self.instance
                && (root.confirmation != Confirmation::Idle || root.pending)
            {
                self.confirm_after.insert(campaign.clone(), after);
            }
        }
        if outcome.is_ok() {
            outcome = self.finish_deletions();
        }
        self.write_health();
        self.start_record();
        while outcome.is_ok() && !signal::stopping() {
            outcome = self.stint();
        }
        let error = outcome.err();
        if let Some(error) = &error {
            eprintln!("sim-host run: {error}");
        }
        let code = u8::from(error.is_some());
        signal::request_stop();
        self.stop(error);
        code
    }

    /// Loads the recorded assignment copy, then reads the store's documents
    /// for at most [`DOCS_WAIT`] and composes the copy, so the copy in
    /// force, or else that read's document, gives the stint from which
    /// `serve` sets the restart waits. No poll runs during that read, so no
    /// `confirm` starts before those waits are set.
    fn restore_assignment(&mut self) -> Result<(), String> {
        if let Err(error) = self.load_copy() {
            self.copy_error = Some(error);
        }
        self.start_docs();
        let until = deadline(DOCS_WAIT);
        while self.docs_pending(until) {
            std::thread::sleep(POLL);
        }
        self.poll_docs()?;
        self.compose()
    }

    fn stint_length(&self) -> Duration {
        self.stint_seconds().map_or(IDLE, Duration::from_secs)
    }

    fn restart_wait(&self) -> Duration {
        self.stint_seconds()
            .map_or_else(|| self.read_stint(), Duration::from_secs)
    }

    /// Fetch retries use the latest parsed document's stint even when an
    /// earlier assignment remains in force. Restart waits use it while no
    /// copy is in force.
    fn read_stint(&self) -> Duration {
        self.latest
            .as_ref()
            .map_or(IDLE, |(document, _)| Duration::from_secs(document.stint))
    }

    fn stint_seconds(&self) -> Option<u64> {
        self.assignment
            .as_ref()
            .map(|assignment| assignment.document.stint)
    }

    fn current(&self) -> Option<&Root> {
        self.state
            .current
            .as_ref()
            .and_then(|campaign| self.state.roots.get(campaign))
            .filter(|root| root.instance == self.instance)
    }

    fn root(&self, campaign: &str) -> Result<&Root, String> {
        self.state
            .roots
            .get(campaign)
            .ok_or_else(|| format!("root {campaign} is not recorded"))
    }

    fn root_mut(&mut self, campaign: &str) -> Result<&mut Root, String> {
        self.state
            .roots
            .get_mut(campaign)
            .ok_or_else(|| format!("root {campaign} is not recorded"))
    }

    fn save(&self) -> Result<(), String> {
        state::save(&self.options.state, &self.state)
    }

    fn load_copy(&mut self) -> Result<(), String> {
        let Some(digest) = self.state.assignment.clone() else {
            return Ok(());
        };
        let assignment = state::copy(&self.options.state, &digest)?;
        if self.on_disk(&assignment.commit) {
            self.probed.insert(Pair::of(&assignment), Verdict::Admitted);
        }
        self.assignment = Some(assignment);
        Ok(())
    }

    fn on_disk(&self, commit: &Commit) -> bool {
        build::installed(&self.options.state, commit)
    }

    /// Whether a fetch of `commit`'s build is running. Its tree can be at
    /// the final path before the fetch syncs `builds/`, and a failed sync
    /// removes it again, so the build is used only after the fetch returns.
    fn fetching(&self, commit: &Commit) -> bool {
        self.fetching_build(&commit.build)
    }

    fn fetching_build(&self, build: &str) -> bool {
        self.fetch
            .as_ref()
            .is_some_and(|fetching| fetching.commit.build == build)
    }

    fn readers(&self, build: &str) -> Vec<&'static str> {
        let sweeping = self.sweep_due.is_some()
            && self
                .assignment
                .as_ref()
                .is_some_and(|assignment| assignment.build() == build);
        let confirming = self
            .confirm
            .as_ref()
            .and_then(|confirming| self.state.roots.get(&confirming.campaign))
            .is_some_and(|root| root.build == build);
        let probing = self
            .probe
            .as_ref()
            .is_some_and(|probing| probing.pair.build == build);
        let passing = self
            .pass
            .as_ref()
            .is_some_and(|passing| passing.builds.contains(build));
        [
            (sweeping, "the sweep"),
            (confirming, "a confirm"),
            (probing, "the profile probe"),
            (passing, "the store pass"),
        ]
        .into_iter()
        .filter_map(|(runs, reader)| runs.then_some(reader))
        .collect()
    }

    fn replacing(&self, build: &str) -> bool {
        self.fetching_build(build)
            || self
                .fetch_waits
                .as_ref()
                .is_some_and(|(waiting, _)| waiting == build)
    }

    fn set_fetch_wait(&mut self, wait: Option<(String, String)>) {
        if self.fetch_waits != wait {
            self.fetch_waits = wait;
            self.write_health();
        }
    }

    fn usable(&self, commit: &Commit) -> bool {
        !self.fetching(commit) && self.on_disk(commit)
    }

    /// `compose` pairs the latest read's document with the selected commit,
    /// even when that commit comes from an earlier read. The flag marks a
    /// commit selected from the latest read.
    fn commit(&self) -> Option<(&Commit, bool)> {
        let (_, latest) = self.latest.as_ref()?;
        if self.usable(latest) {
            return Some((latest, true));
        }
        if let Some(fetched) = &self.fetched
            && self.usable(fetched)
        {
            return Some((fetched, false));
        }
        let previous = self.assignment.as_ref()?;
        self.usable(&previous.commit)
            .then_some((&previous.commit, false))
    }

    fn wanted(&self) -> Option<Pair> {
        let (document, _) = self.latest.as_ref()?;
        Some(Pair::new(&self.commit()?.0.build, &document.profiles))
    }

    fn release_fetched(&mut self) -> Option<String> {
        let (Some((document, named)), Some(fetched)) = (&self.latest, &self.fetched) else {
            return None;
        };
        if named.build == fetched.build {
            return None;
        }
        let pair = Pair::new(&fetched.build, &document.profiles);
        let earlier = || {
            self.probed
                .iter()
                .find_map(|(probed, verdict)| match verdict {
                    Verdict::Refused(reason) if probed.build == fetched.build => {
                        Some(refused(probed, reason))
                    }
                    _ => None,
                })
        };
        let refusal = match self.probed.get(&pair) {
            Some(Verdict::Refused(reason)) => Some(refused(&pair, reason)),
            _ if self.usable(named) => None,
            _ if !self.fetching(fetched) && !self.on_disk(fetched) => earlier(),
            _ => return None,
        };
        self.fetched = None;
        refusal
    }

    /// Puts in force the copy of the latest read's document with the
    /// commit of the build to sweep, once the copy is stored and recorded.
    /// A change requires a completed read and a usable build. A copy that
    /// is too long or cannot
    /// be stored is refused: the previous copy stays in force, and
    /// `copy_error` names the refusal until a later call accepts a copy.
    fn compose(&mut self) -> Result<(), String> {
        let released = self.release_fetched();
        let selected = self.latest.as_ref().and_then(|(document, _)| {
            let (commit, latest) = self.commit()?;
            let assignment = Assignment {
                document: document.clone(),
                commit: commit.clone(),
            };
            Some((assignment, latest))
        });
        let wanted = selected
            .as_ref()
            .map(|(assignment, _)| Pair::of(assignment));
        let serving = self.assignment.as_ref().map(Pair::of);
        self.probed.retain(|probed, _| {
            Some(probed) == wanted.as_ref() || Some(probed) == serving.as_ref()
        });
        if let Some(refusal) = released
            && !selected.as_ref().is_some_and(|(_, latest)| *latest)
        {
            self.copy_error = Some(refusal);
            return Ok(());
        }
        let (Some((assignment, latest)), Some(pair)) = (selected, wanted) else {
            return Ok(());
        };
        let note = match self.probed.get(&pair) {
            None => return Ok(()),
            Some(Verdict::Refused(reason)) => {
                self.copy_error = Some(refused(&pair, reason));
                return Ok(());
            }
            Some(Verdict::Admitted) => None,
            Some(Verdict::Unprobed) => Some(probe::UNPROBED.to_owned()),
        };
        let bytes = serde_json::to_vec(&assignment).map_err(|error| error.to_string())?;
        if bytes.len() as u64 > crate::assignment::COPY_BOUND {
            self.copy_error = Some(format!(
                "the stored copy would hold {} bytes, past {}",
                bytes.len(),
                crate::assignment::COPY_BOUND
            ));
            return Ok(());
        }
        let digest = file::sha256(&bytes);
        let recorded = self.state.assignment.as_deref() == Some(digest.as_str());
        let copy = state::assignment_path(&self.options.state, &digest);
        let stored = file::read(&copy, crate::assignment::COPY_BOUND)
            .ok()
            .flatten();
        if (!recorded || stored.as_deref() != Some(bytes.as_slice()))
            && let Err(error) = file::replace(&copy, &bytes)
        {
            self.copy_error = Some(format!("{}: {error}", copy.display()));
            return Ok(());
        }
        if !recorded {
            self.state.assignment = Some(digest);
            self.save()?;
        }
        self.assignment = Some(assignment);
        self.probed.retain(|probed, _| *probed == pair);
        self.copy_error = note;
        if latest {
            self.fetched = None;
        }
        Ok(())
    }

    /// The health record's `assignment_error`: the copy's error ahead of
    /// the read's, so the record states why the assignment in force is not
    /// a copy of the store's documents as they read now.
    fn assignment_error(&self) -> Option<String> {
        both(self.copy_error.as_deref(), self.read_error.as_deref())
    }

    fn assigned(&self) -> Option<String> {
        self.latest
            .as_ref()
            .map(|(_, commit)| commit.build.clone())
            .or_else(|| {
                self.assignment
                    .as_ref()
                    .map(|assignment| assignment.build().to_owned())
            })
    }

    fn start_pass(&mut self) {
        if self.pass.is_some() || signal::stopping() {
            return;
        }
        let (mut input, builds, left) = self.pass_input();
        self.confirmed_since.clear();
        let handle = std::thread::spawn(move || pass::pass(&mut input));
        self.pass = Some(Passing {
            builds,
            left,
            handle,
        });
    }

    fn pass_input(&mut self) -> (pass::Input, BTreeSet<String>, BTreeSet<String>) {
        let (roots, left): (BTreeMap<String, Root>, BTreeMap<String, Root>) = self
            .state
            .roots
            .iter()
            .map(|(campaign, root)| (campaign.clone(), root.clone()))
            .partition(|(_, root)| !self.replacing(&root.build));
        let builds = roots
            .values()
            .filter(|root| root.instance == self.instance && !root.deleting)
            .map(|root| root.build.clone())
            .collect();
        let current = self.state.current.clone();
        let observed = if current.as_ref().is_some_and(|key| left.contains_key(key)) {
            None
        } else {
            self.observed.take()
        };
        let input = pass::Input {
            bucket: self.bucket.clone(),
            state: self.options.state.clone(),
            instance: self.instance.clone(),
            roots,
            current,
            assigned: self.assigned(),
            confirming: self
                .confirm
                .as_ref()
                .map(|confirming| confirming.campaign.clone()),
            stint_seconds: self.stint_seconds(),
            observed,
            at_rest: false,
        };
        (input, builds, left.into_keys().collect())
    }

    fn record_uploads(&mut self, output: &Output, left: &BTreeSet<String>) {
        self.upload_errors.retain(|error| {
            left.iter().any(|campaign| {
                error
                    .strip_prefix(campaign.as_str())
                    .is_some_and(|rest| rest.starts_with(": "))
            })
        });
        self.upload_errors.extend(output.errors.iter().cloned());
    }

    fn poll_pass(&mut self) -> Result<(), String> {
        if !self
            .pass
            .as_ref()
            .is_some_and(|passing| passing.handle.is_finished())
        {
            return Ok(());
        }
        let passing = self.pass.take().expect("a finished pass");
        let output = passing
            .handle
            .join()
            .map_err(|_| "the store pass panicked".to_owned())?;
        // A stop halts the pass's store calls, and the final upload records
        // its own errors.
        if !signal::stopping() {
            self.record_uploads(&output, &passing.left);
        }
        let assigned = self.assigned();
        for (campaign, stamp) in output.deletable {
            let confirming = self
                .confirm
                .as_ref()
                .is_some_and(|confirming| confirming.campaign == campaign);
            let retirable = self.state.current.as_deref() != Some(campaign.as_str())
                && !confirming
                && !self.confirmed_since.contains(&campaign);
            let dir = state::roots(&self.options.state).join(&campaign);
            let Some(root) = self.state.roots.get(&campaign) else {
                continue;
            };
            if !(retirable
                && assigned
                    .as_deref()
                    .is_some_and(|assigned| assigned != root.build)
                && root.confirmation == Confirmation::Idle
                && !root.pending)
            {
                continue;
            }
            // The root's lock excludes `campaign sweep`, and the lock of
            // `confirm/state` excludes `campaign` commands that write
            // findings. Both are held from the stamp's second reading
            // through the mark and the rename of the root out of place.
            // `campaign confirm` writes `confirm/confirmed` after it drops
            // the lock of `confirm/state`, so the checks above keep a
            // confirm off the root: `confirming`, `pending` and
            // `confirmed_since` skip a root whose confirm is running or
            // started since the pass began. Each confirm starts after
            // `poll_pass` returns, when both locks are released.
            let Ok(held) = file::lock_dir(&dir) else {
                continue;
            };
            let Ok(state_held) = file::lock_dir(&dir.join("confirm/state")) else {
                continue;
            };
            if snapshot::stamp(&dir) == stamp {
                self.root_mut(&campaign)?.deleting = true;
                self.save()?;
                // A failed rename leaves the marked root in place, and
                // `finish_deletions` below discards it and names the error.
                let _ = file::detach(&dir);
            }
            drop(state_held);
            drop(held);
        }
        self.finish_deletions()?;
        self.write_health();
        Ok(())
    }

    fn start_docs(&mut self) {
        if self.docs.is_none() && !signal::stopping() {
            let bucket = self.bucket.clone();
            let scratch = self.options.state.join("store");
            self.docs = Some(std::thread::spawn(move || pass::docs(&bucket, &scratch)));
        }
    }

    /// Whether a read of the store's documents is still running before
    /// `until` with no stop requested.
    fn docs_pending(&self, until: Instant) -> bool {
        !signal::stopping()
            && Instant::now() < until
            && self.docs.as_ref().is_some_and(|docs| !docs.is_finished())
    }

    fn read_docs(&mut self) -> Result<(), String> {
        self.start_docs();
        let until = deadline(DOCS_WAIT);
        while self.docs_pending(until) {
            self.tick()?;
            std::thread::sleep(POLL);
        }
        self.poll_docs()
    }

    fn poll_docs(&mut self) -> Result<(), String> {
        if !self.docs.as_ref().is_some_and(JoinHandle::is_finished) {
            return Ok(());
        }
        let read = self
            .docs
            .take()
            .expect("a finished read")
            .join()
            .map_err(|_| "the assignment read panicked".to_owned())?;
        match read {
            Ok(docs) => {
                if self.latest.as_ref().map(|(_, commit)| commit) != Some(&docs.1) {
                    self.fetch_after = None;
                }
                self.latest = Some(docs);
                self.read_error = None;
            }
            Err(error) if signal::stopping() => drop(error),
            Err(error) => self.read_error = Some(error),
        }
        Ok(())
    }

    fn start_fetch(&mut self) {
        if self.fetch.is_some()
            || signal::stopping()
            || self.fetch_after.is_some_and(|after| Instant::now() < after)
        {
            return;
        }
        let Some((_, commit)) = self.latest.clone() else {
            return;
        };
        let Some(due) = build::absent(&self.options.state, &commit) else {
            self.fetch_error = None;
            self.set_fetch_wait(None);
            return;
        };
        let readers = self.readers(&commit.build);
        if !readers.is_empty() {
            let note = format!(
                "the fetch of builds/{} waits for {} to end: {due}",
                commit.build,
                readers.join(", ")
            );
            self.set_fetch_wait(Some((commit.build, note)));
            return;
        }
        self.set_fetch_wait(None);
        let bucket = self.bucket.clone();
        let state = self.options.state.clone();
        let reserve = self.options.disk_reserve;
        let fetched = commit.clone();
        let handle = std::thread::spawn(move || build::fetch(&bucket, &state, &fetched, reserve));
        self.fetch = Some(Fetching { commit, handle });
    }

    fn poll_fetch(&mut self) -> Result<(), String> {
        if !self
            .fetch
            .as_ref()
            .is_some_and(|fetching| fetching.handle.is_finished())
        {
            return Ok(());
        }
        let fetching = self.fetch.take().expect("a finished fetch");
        let fetched = fetching
            .handle
            .join()
            .map_err(|_| "the build fetch panicked".to_owned())?;
        let build = &fetching.commit.build;
        self.probed.retain(|pair, _| pair.build != *build);
        if self
            .probe_after
            .as_ref()
            .is_some_and(|(pair, _)| pair.build == *build)
        {
            self.probe_after = None;
        }
        if let Some(probing) = &mut self.probe
            && probing.pair.build == *build
        {
            probing.stale = true;
        }
        match fetched {
            Ok(()) => {
                if self.current().is_some_and(|root| root.build == *build) {
                    self.observed = None;
                }
                self.fetched = Some(fetching.commit);
                self.fetch_error = None;
                self.adopted = true;
            }
            Err(error) if signal::stopping() => drop(error),
            Err(error) => {
                let named = self
                    .latest
                    .as_ref()
                    .is_some_and(|(_, commit)| *commit == fetching.commit);
                self.fetch_error = Some(error);
                if named {
                    self.fetch_after = Some(deadline(self.read_stint()));
                }
            }
        }
        self.write_health();
        Ok(())
    }

    fn start_probe(&mut self) {
        if self.probe.is_some() || signal::stopping() {
            return;
        }
        let Some((document, _)) = &self.latest else {
            return;
        };
        let Some((commit, _)) = self.commit() else {
            return;
        };
        let pair = Pair::new(&commit.build, &document.profiles);
        let waits = self
            .probe_after
            .as_ref()
            .is_some_and(|(failed, after)| *failed == pair && Instant::now() < *after);
        if waits || self.probed.contains_key(&pair) || self.replacing(&pair.build) {
            return;
        }
        let state = self.options.state.clone();
        let probed = pair.clone();
        let spawned =
            std::thread::Builder::new().spawn(move || probe::probe(&state, &probed, Halt::OnStop));
        match spawned {
            Ok(handle) => {
                self.probe = Some(Probing {
                    pair,
                    handle,
                    stale: false,
                });
            }
            Err(error) => self.no_verdict(pair, &format!("its thread did not start: {error}")),
        }
    }

    fn no_verdict(&mut self, pair: Pair, error: &str) {
        self.copy_error = Some(format!(
            "the profile probe of builds/{} gave no verdict: {error}",
            pair.build
        ));
        self.probe_after = Some((pair, deadline(self.stint_length())));
        self.write_health();
    }

    fn poll_probe(&mut self) -> Result<(), String> {
        if !self
            .probe
            .as_ref()
            .is_some_and(|probing| probing.handle.is_finished())
        {
            return Ok(());
        }
        let probing = self.probe.take().expect("a finished probe");
        let judged = probing
            .handle
            .join()
            .map_err(|_| "the profile probe panicked".to_owned())?;
        if probing.stale || signal::stopping() {
            return Ok(());
        }
        let wanted = self.wanted().as_ref() == Some(&probing.pair);
        let fetched = self.latest.as_ref().zip(self.fetched.as_ref()).is_some_and(
            |((document, _), fetched)| {
                probing.pair == Pair::new(&fetched.build, &document.profiles)
            },
        );
        match judged {
            Ok(verdict) if wanted || (fetched && matches!(verdict, Verdict::Refused(_))) => {
                self.probed.insert(probing.pair, verdict);
                self.adopted = true;
            }
            Err(error) if wanted => self.no_verdict(probing.pair, &error),
            _ => {}
        }
        Ok(())
    }

    fn finish_deletions(&mut self) -> Result<(), String> {
        let mut errors = Vec::new();
        let deleting: Vec<String> = self
            .state
            .roots
            .iter()
            .filter(|(_, root)| root.deleting && root.instance == self.instance)
            .map(|(campaign, _)| campaign.clone())
            .collect();
        for campaign in deleting {
            let dir = state::roots(&self.options.state).join(&campaign);
            let held = match file::lock_dir(&dir) {
                Ok(held) => held,
                Err(error) if matches!(error.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP)) => {
                    None
                }
                Err(error) => {
                    errors.push(format!("{}: {error}", dir.display()));
                    continue;
                }
            };
            let mut removed = true;
            for dir in [
                dir.clone(),
                snapshot::uploads(&self.options.state).join(&campaign),
            ] {
                if let Err(error) = file::discard(&dir) {
                    errors.push(format!("{}: {error}", dir.display()));
                    removed = false;
                }
            }
            drop(held);
            let nonce = self.state.roots[&campaign].nonce.clone();
            let group = self.layout.confirm_root(&nonce);
            for group in [group.join("controller"), group] {
                match std::fs::remove_dir(&group) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => {
                        errors.push(format!("{}: {error}", group.display()));
                        removed = false;
                    }
                }
            }
            if removed {
                self.state.roots.remove(&campaign);
                self.lines.remove(&campaign);
                self.confirm_after.remove(&campaign);
                self.save()?;
            }
        }
        if let Some(digest) = &self.state.assignment {
            let kept = format!("{digest}.json");
            let copies = state::assignments(&self.options.state);
            let listed = entries(&copies).unwrap_or_else(|error| {
                errors.push(format!("{}: {error}", copies.display()));
                Vec::new()
            });
            for entry in listed {
                let name = entry.file_name().to_string_lossy().into_owned();
                let copy = name
                    .strip_prefix('.')
                    .and_then(|name| name.strip_suffix(".json.staged"))
                    .or_else(|| name.strip_suffix(".json"));
                // Every copy is a regular file. `remove_file` fails on a
                // directory under a copy's name, which stays and is named
                // under `cleanup_error`, and unlinks any other entry itself.
                if name != kept
                    && copy.is_some_and(file::is_sha256)
                    && let Err(error) = std::fs::remove_file(entry.path())
                {
                    errors.push(format!("{}: {error}", entry.path().display()));
                }
            }
        }
        let builds = build::builds(&self.options.state);
        let held = match file::existing_private_dir(&builds) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                errors.push(format!("{}: {error}", builds.display()));
                false
            }
            _ => true,
        };
        if held && self.latest.is_some() {
            let mut kept: BTreeSet<String> = self
                .state
                .roots
                .values()
                .map(|root| root.build.clone())
                .collect();
            kept.extend(self.assigned());
            kept.extend(
                self.assignment
                    .as_ref()
                    .map(|assignment| assignment.build().to_owned()),
            );
            kept.extend(self.fetched.as_ref().map(|commit| commit.build.clone()));
            let fetching = self
                .fetch
                .as_ref()
                .map(|fetching| fetching.commit.build.clone());
            kept.extend(fetching.clone());
            kept.extend(
                self.probe
                    .as_ref()
                    .map(|probing| probing.pair.build.clone()),
            );
            let listed = entries(&builds).unwrap_or_else(|error| {
                errors.push(format!("{}: {error}", builds.display()));
                Vec::new()
            });
            for entry in listed {
                let name = entry.file_name().to_string_lossy().into_owned();
                let staging = name.strip_prefix(".fetch-");
                let stale = match staging {
                    Some(build) => fetching.as_deref() != Some(build),
                    None => {
                        file::is_sha256(&name)
                            && entry.file_type().is_ok_and(|kind| kind.is_dir())
                            && !kept.contains(&name)
                    }
                };
                if !stale {
                    continue;
                }
                let removed = if staging.is_some() {
                    file::remove_entry(&entry.path())
                } else {
                    file::discard(&entry.path())
                };
                if let Err(error) = removed {
                    errors.push(format!("{}: {error}", entry.path().display()));
                }
            }
        }
        let trash = [
            state::roots(&self.options.state),
            snapshot::uploads(&self.options.state),
        ];
        for dir in held.then_some(builds).into_iter().chain(trash) {
            if let Err(error) = file::sweep_trash(&dir) {
                errors.push(format!("{}: {error}", dir.display()));
            }
        }
        self.cleanup_error = (!errors.is_empty()).then(|| errors.join("; "));
        Ok(())
    }

    fn root_for(&mut self, assignment: &Assignment) -> Result<RootChoice, String> {
        let slots = self.options.host.confirm_slots;
        let mut carried = None;
        if let Some(root) = self.current()
            && assignment.binds(root)
            && root.confirm_slots == slots
        {
            if root.failures < FAILURES {
                return Ok(RootChoice::Ready(root.campaign()));
            }
            carried = root.retry.clone();
        }
        let nonce = host::random_hex(16).map_err(|error| format!("a root nonce: {error}"))?;
        let root = Root {
            name: assignment.document.name.clone(),
            instance: self.instance.clone(),
            nonce,
            build: assignment.build().to_owned(),
            counts: assignment.document.counts.clone(),
            confirm_slots: slots,
            stints: 0,
            failures: 0,
            cpu_usec: 0,
            capacity_usec: 0,
            alarm: false,
            confirmation: Confirmation::Idle,
            pending: false,
            retry: carried,
            deleting: false,
        };
        let campaign = root.campaign();
        let previous = self.state.current.replace(campaign.clone());
        self.state.roots.insert(campaign.clone(), root);
        if let Err(error) = self.save() {
            self.state.roots.remove(&campaign);
            self.state.current = previous;
            return Ok(RootChoice::Blocked(format!(
                "a new root is not recorded: {error}"
            )));
        }
        self.sample = None;
        self.observed = None;
        Ok(RootChoice::Ready(campaign))
    }

    fn observe_current(&mut self) {
        if self.observed.is_some() {
            return;
        }
        let Some(root) = self.current().cloned() else {
            return;
        };
        if root.instance != self.instance || self.fetching_build(&root.build) {
            return;
        }
        let sweep = state::roots(&self.options.state)
            .join(root.campaign())
            .join("sweep.json");
        self.observed = match file::exists(&sweep) {
            Ok(true) => Some(snapshot::observe(
                &self.options.state,
                &root,
                Halt::At(deadline(OBSERVE_WAIT)),
            )),
            Ok(false) => None,
            Err(error) => Some(Err(format!("{}: {error}", sweep.display()))),
        };
    }

    fn stint(&mut self) -> Result<(), String> {
        self.read_docs()?;
        if signal::stopping() {
            return Ok(());
        }
        self.poll_fetch()?;
        self.poll_probe()?;
        self.compose()?;
        self.observe_current();
        // `start_fetch` gives a pending tree replacement priority over a
        // new store pass.
        self.start_fetch();
        self.start_pass();
        let Some(assignment) = self.assignment.clone() else {
            let reason = self
                .fetch_error
                .clone()
                .or_else(|| self.assignment_error())
                .unwrap_or_else(|| "waiting for the assignment and its build".into());
            return self.pause(Phase::Blocked, reason, IDLE);
        };
        let wait = Duration::from_secs(assignment.document.stint);
        if self.fetching(&assignment.commit) {
            let reason = format!("builds/{} is being fetched", assignment.build());
            return self.pause(Phase::Blocked, reason, wait);
        }
        if let Some(reason) = build::absent(&self.options.state, &assignment.commit) {
            return self.pause(Phase::Blocked, reason, wait);
        }
        let campaign = match self.root_for(&assignment)? {
            RootChoice::Ready(campaign) => campaign,
            RootChoice::Blocked(reason) => return self.pause(Phase::Blocked, reason, wait),
        };
        self.reap_confirm()?;
        let stint_ms = assignment.document.stint.saturating_mul(1000);
        let (remaining, rewrite) = retry_wait(
            self.root(&campaign)?.retry.as_ref(),
            &host::boot_id(),
            host::boot_ms(),
            stint_ms,
        );
        if remaining > 0 {
            if let Some(retry) = rewrite {
                self.root_mut(&campaign)?.retry = Some(retry);
                self.save()?;
            }
            let reason = format!(
                "a failed sweep of the root starts again in {} s",
                remaining.div_ceil(1000)
            );
            return self.pause(Phase::Waiting, reason, Duration::from_millis(remaining));
        }
        if let Confirmation::Held(reason) = &self.root(&campaign)?.confirmation {
            let reason = format!("confirm is held: {reason}");
            return self.pause(Phase::Held, reason, wait);
        }
        let roots = state::roots(&self.options.state);
        match file::free_bytes(&roots) {
            Ok(free) if free < self.options.disk_reserve => {
                let reason = format!(
                    "{free} bytes are free under {}, below the reserve of {}",
                    roots.display(),
                    self.options.disk_reserve
                );
                return self.pause(Phase::Full, reason, wait);
            }
            Ok(_) => {}
            Err(error) => {
                let reason = format!("{}: {error}", roots.display());
                return self.pause(Phase::Blocked, reason, wait);
            }
        }
        if self.root(&campaign)?.stints == u64::MAX {
            let reason = format!("root {campaign} has no stint number left");
            return self.pause(Phase::Blocked, reason, wait);
        }
        let host = &self.options.host;
        let Some(workers) =
            check::workers(host::online_cpus(), host.confirm_slots, host.system_cores)
        else {
            let reason = format!(
                "the partition leaves no worker count from 1 to {}",
                check::WORKERS_MAX
            );
            return self.pause(Phase::Blocked, reason, wait);
        };
        let demand = check::demand(
            workers,
            assignment.document.memory,
            host.confirm_slots,
            self.options.system_memory,
        );
        match host::memory_bytes() {
            Ok(memory) if demand <= memory => {}
            Ok(memory) => {
                let reason = format!(
                    "workers, confirmation and the system reserve need {demand} bytes of \
                     memory and the host has {memory}"
                );
                return self.pause(Phase::Blocked, reason, wait);
            }
            Err(error) => {
                let reason = format!("the host's memory: {error}");
                return self.pause(Phase::Blocked, reason, wait);
            }
        }
        if signal::stopping() {
            return Ok(());
        }
        self.sweep(&assignment, &campaign, workers)
    }

    fn sweep_args(&self, assignment: &Assignment, campaign: &str, workers: u64) -> Vec<String> {
        let root = state::roots(&self.options.state).join(campaign);
        let archive = build::archive(&self.options.state, assignment.build());
        let document = &assignment.document;
        let mut args: Vec<String> = [
            "sweep",
            "--root",
            &root.to_string_lossy(),
            "--archive",
            &archive.to_string_lossy(),
            "--campaign",
            campaign,
            "--profiles",
            &document.profiles.join(","),
            "--workers",
            &workers.to_string(),
            "--batch",
            &document.batch.to_string(),
            "--wall",
            &document.wall.to_string(),
            "--for",
            &document.stint.to_string(),
            "--memory",
            &document.memory.to_string(),
            "--processes",
            &document.processes.to_string(),
            "--cgroup-root",
            &self.layout.campaign.to_string_lossy(),
        ]
        .map(str::to_owned)
        .into();
        for (key, count) in &document.counts {
            args.push("--set".into());
            args.push(format!("{key}={count}"));
        }
        args
    }

    fn sweep(
        &mut self,
        assignment: &Assignment,
        campaign: &str,
        workers: u64,
    ) -> Result<(), String> {
        let wait = Duration::from_secs(assignment.document.stint);
        let args = self.sweep_args(assignment, campaign, workers);
        let started = Instant::now();
        let before = usage(&self.layout.sweep());
        let spawned = child::spawn(
            "sweep",
            &build::campaign(&self.options.state, assignment.build()),
            &args,
            &logs(&self.options.state),
        );
        let mut sweep = match spawned {
            Ok(sweep) => sweep,
            Err(error) => {
                self.sample = None;
                let reason = format!("campaign sweep did not start: {error}");
                self.record_failure(campaign, wait)?;
                return self.pause(Phase::Waiting, reason, wait);
            }
        };
        self.sweep_due = started.checked_add(sweep_limit(&assignment.document));
        let watched = self.watch(campaign, &mut sweep);
        self.sweep_due = None;
        let code = match watched {
            Ok(code) => code,
            Err(error) => {
                if let Some(confirming) = &mut self.confirm {
                    confirming.child.terminate();
                }
                sweep.stop();
                return Err(error);
            }
        };
        let cpu = used(before, usage(&self.layout.sweep()));
        let wall = started.elapsed();
        let wall_usec = u64::try_from(wall.as_micros()).unwrap_or(u64::MAX);
        let capacity = host::online_cpus().saturating_mul(wall_usec);
        self.exits.insert("sweep".into(), code);
        let stopping = signal::stopping();
        let root = self.root_mut(campaign)?;
        if let Some(cpu) = cpu {
            root.cpu_usec = root.cpu_usec.saturating_add(cpu);
            root.capacity_usec = root.capacity_usec.saturating_add(capacity);
        }
        let stint = root.stints;
        let accepted = matches!(code, 0 | 1);
        if accepted {
            root.failures = 0;
            root.alarm = code == 1;
        }
        let swept = root.clone();
        let failed = !accepted && !stopping;
        // The exit's outcome is saved before the observation, which can take
        // a minute, so a kill during it keeps the CPU sums, the failure
        // count and the retry wait.
        if failed {
            self.record_failure(campaign, wait)?;
        } else {
            self.save()?;
        }
        self.observed = Some(snapshot::observe(
            &self.options.state,
            &swept,
            Halt::At(deadline(OBSERVE_WAIT)),
        ));
        if failed {
            self.sample = None;
            let reason = format!("campaign sweep exited {code}: {}", sweep.reason());
            return self.pause(Phase::Waiting, reason, wait);
        }
        self.sample = cpu.map(|cpu| Sample {
            stint,
            cpu,
            capacity,
        });
        self.write_health();
        Ok(())
    }

    fn watch(&mut self, campaign: &str, sweep: &mut Child) -> Result<i32, String> {
        let root = self.root_mut(campaign)?;
        root.stints = root
            .stints
            .checked_add(1)
            .ok_or_else(|| format!("root {campaign} has no stint number left"))?;
        root.retry = None;
        self.save()?;
        self.phase = Phase::Sweeping;
        self.reason = None;
        self.write_health();
        loop {
            if signal::stopping() {
                sweep.terminate();
            }
            match sweep.try_exit() {
                Ok(Some(code)) => return Ok(code),
                Ok(None) => {}
                Err(error) => return Err(format!("waiting for campaign sweep: {error}")),
            }
            self.tick()?;
            std::thread::sleep(POLL);
        }
    }

    /// Counts one failed sweep of `campaign` and saves a retry wait of
    /// `wait` on this boot's clock.
    fn record_failure(&mut self, campaign: &str, wait: Duration) -> Result<(), String> {
        let wait_ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
        let retry = Retry {
            boot: host::boot_id(),
            until_ms: host::boot_ms().saturating_add(wait_ms),
        };
        let root = self.root_mut(campaign)?;
        root.failures = root.failures.saturating_add(1);
        root.retry = Some(retry);
        self.save()
    }

    fn pause(&mut self, phase: Phase, reason: String, wait: Duration) -> Result<(), String> {
        self.phase = phase;
        self.reason = Some(reason);
        self.write_health();
        let until = deadline(wait);
        self.adopted = false;
        while !signal::stopping() && Instant::now() < until {
            self.tick()?;
            let released = match phase {
                Phase::Held => self
                    .current()
                    .is_some_and(|root| !matches!(root.confirmation, Confirmation::Held(_))),
                Phase::Blocked => self.adopted,
                _ => false,
            };
            if released {
                break;
            }
            std::thread::sleep(POLL);
        }
        Ok(())
    }

    fn tick(&mut self) -> Result<(), String> {
        if signal::stopping()
            && let Some(confirming) = &mut self.confirm
        {
            confirming.child.terminate();
        }
        self.reap_confirm()?;
        // `poll_docs` runs first so the store pass keeps the build that a
        // returned read names.
        self.poll_docs()?;
        self.poll_pass()?;
        self.poll_fetch()?;
        self.poll_probe()?;
        self.poll_record();
        self.start_fetch();
        self.start_probe();
        if self.confirm.is_none()
            && !signal::stopping()
            && let Some(campaign) = self.next_confirm()
        {
            self.start_confirm(&campaign)?;
        }
        let heartbeat = (self.stint_length() / 2).clamp(HEARTBEAT_MIN, HEARTBEAT_MAX);
        if self
            .health_written
            .is_none_or(|written| written.elapsed() >= heartbeat)
        {
            self.write_health();
        }
        self.start_record();
        Ok(())
    }

    fn next_confirm(&mut self) -> Option<String> {
        let current = self.current().map(Root::campaign);
        let earlier = self.next_earlier(current.as_deref());
        let order = if current.is_some() && self.last_confirmed == current {
            [(earlier, true), (current, false)]
        } else {
            [(current, false), (earlier, true)]
        };
        for (campaign, is_earlier) in order {
            let Some(campaign) = campaign else { continue };
            // Returning the current campaign first leaves `earlier_cursor`
            // unchanged, preserving the earlier campaign's turn.
            if is_earlier {
                self.earlier_cursor = Some(campaign.clone());
            }
            if self.wants_confirm(&campaign) {
                return Some(campaign);
            }
        }
        None
    }

    fn next_earlier(&self, current: Option<&str>) -> Option<String> {
        let own = |(campaign, root): &(&String, &Root)| {
            root.instance == self.instance && !root.deleting && Some(campaign.as_str()) != current
        };
        let after = self.earlier_cursor.as_deref().and_then(|cursor| {
            self.state
                .roots
                .range::<str, _>((Bound::Excluded(cursor), Bound::Unbounded))
                .find(own)
        });
        after
            .or_else(|| self.state.roots.iter().find(own))
            .map(|(campaign, _)| campaign.clone())
    }

    fn wants_confirm(&mut self, campaign: &str) -> bool {
        self.wants_confirm_at(campaign, Instant::now())
    }

    /// Whether a confirm of `campaign` is to start at `now`. None is ahead of
    /// the campaign's deadline in `confirm_after`, whatever its state.
    fn wants_confirm_at(&mut self, campaign: &str, now: Instant) -> bool {
        let Some(root) = self.state.roots.get(campaign) else {
            return false;
        };
        if root.instance != self.instance
            || self.replacing(&root.build)
            || root.confirm_slots > self.options.host.confirm_slots
            || self
                .confirm_after
                .get(campaign)
                .is_some_and(|after| now < *after)
        {
            return false;
        }
        let root = root.clone();
        let current = self.state.current.as_deref() == Some(campaign);
        match &root.confirmation {
            Confirmation::Held(_) => !(current && self.phase == Phase::Sweeping),
            Confirmation::Backlog(_) => {
                self.unread(&root) == Some(true) || (!current && root.pending)
            }
            Confirmation::Failed(_) => true,
            Confirmation::Idle => root.pending || self.unread(&root) == Some(true),
        }
    }

    fn root_dir(&self, root: &Root) -> PathBuf {
        state::roots(&self.options.state).join(root.campaign())
    }

    fn unread(&mut self, root: &Root) -> Option<bool> {
        let dir = self.root_dir(root);
        let Ok(cursor) = snapshot::cursor(&dir) else {
            return None;
        };
        let lines = self.lines.entry(root.campaign()).or_default();
        // A list that cannot be read starts a confirm, so `campaign` names
        // the fault. `campaign` reads a symlink at the list's path without
        // a fault, so that list starts none; the store pass names it under
        // `upload_error` and keeps the root.
        let count = match lines.scan(&dir.join("suspects.jsonl"), lines::BUDGET) {
            Ok(count) => count,
            Err(error) if error.raw_os_error() == Some(libc::ELOOP) => return None,
            Err(_) => return Some(true),
        };
        let Ok(confirmed) = snapshot::count(&dir, cursor) else {
            return Some(true);
        };
        if count.lines > confirmed {
            Some(true)
        } else if count.complete {
            Some(false)
        } else {
            None
        }
    }

    fn start_confirm(&mut self, campaign: &str) -> Result<(), String> {
        let root = self.root(campaign)?.clone();
        if let Err(reason) = build::verify_recorded(&self.options.state, &root.build) {
            return self.confirmed(campaign, Some(Confirmation::Failed(reason)), false);
        }
        if let Err(reason) = snapshot::cursor(&self.root_dir(&root)) {
            return self.confirmed(campaign, Some(Confirmation::Failed(reason)), false);
        }
        let list = self.root_dir(&root).join(snapshot::SUSPECTS);
        if let Err(error) = file::open_plain(&list)
            && error.raw_os_error() == Some(libc::ELOOP)
        {
            let reason = format!("{} is a symbolic link", list.display());
            return self.confirmed(campaign, Some(Confirmation::Failed(reason)), false);
        }
        let group = match cgroup::make_confirm_root(&self.layout, &root.nonce) {
            Ok(group) => group,
            Err(error) => {
                let reason = format!("the confirmation cgroup: {error}");
                return self.confirmed(campaign, Some(Confirmation::Failed(reason)), false);
            }
        };
        self.root_mut(campaign)?.pending = true;
        self.save()?;
        self.confirmed_since.insert(campaign.to_owned());
        let args: Vec<String> = [
            "confirm",
            "--root",
            &self.root_dir(&root).to_string_lossy(),
            "--archive",
            &build::archive(&self.options.state, &root.build).to_string_lossy(),
            "--slots",
            &root.confirm_slots.to_string(),
            "--cgroup-root",
            &group.to_string_lossy(),
        ]
        .map(str::to_owned)
        .into();
        match child::spawn(
            "confirm",
            &build::campaign(&self.options.state, &root.build),
            &args,
            &logs(&self.options.state),
        ) {
            Ok(child) => {
                self.confirm = Some(Confirming {
                    child,
                    campaign: campaign.to_owned(),
                });
                self.last_confirmed = Some(campaign.to_owned());
                self.write_health();
                Ok(())
            }
            Err(error) => {
                let reason = format!("campaign confirm did not start: {error}");
                self.confirmed(campaign, Some(Confirmation::Failed(reason)), false)
            }
        }
    }

    fn reap_confirm(&mut self) -> Result<(), String> {
        let Some(mut confirming) = self.confirm.take() else {
            return Ok(());
        };
        let code = match confirming.child.try_exit() {
            Ok(Some(code)) => code,
            Ok(None) => {
                self.confirm = Some(confirming);
                return Ok(());
            }
            Err(error) => {
                self.confirm = Some(confirming);
                return Err(format!("waiting for campaign confirm: {error}"));
            }
        };
        self.finish_confirm(&confirming, code)
    }

    fn finish_confirm(&mut self, confirming: &Confirming, code: i32) -> Result<(), String> {
        self.exits.insert("confirm".into(), code);
        self.confirm_exit_root = Some(confirming.campaign.clone());
        if confirming.child.terminated() {
            self.write_health();
            return Ok(());
        }
        let report = report(confirming.child.stdout_path());
        let dispatch = report.as_ref().and_then(|report| report.dispatch.clone());
        let reason = format!(
            "campaign confirm exited {code}: {}",
            confirming.child.reason()
        );
        let outcome = match code {
            0 => dispatch
                .as_deref()
                .filter(|dispatch| *dispatch != INTERRUPTED)
                .map(|_| Confirmation::Idle),
            4 if backlog_only(report.as_ref(), confirming.child.stderr().as_deref()) => {
                Some(Confirmation::Backlog(reason))
            }
            4 => Some(Confirmation::Held(reason)),
            _ => Some(Confirmation::Failed(reason)),
        };
        let drained = code == 0 && dispatch.as_deref() == Some(QUEUE_EMPTY);
        self.confirmed(&confirming.campaign, outcome, drained)
    }

    fn confirmed(
        &mut self,
        campaign: &str,
        outcome: Option<Confirmation>,
        drained: bool,
    ) -> Result<(), String> {
        let stint = self.stint_length();
        if let Some(root) = self.state.roots.get_mut(campaign) {
            let settled = outcome.is_some();
            if let Some(outcome) = outcome {
                root.confirmation = match (&root.confirmation, outcome) {
                    (
                        Confirmation::Held(_),
                        Confirmation::Backlog(reason) | Confirmation::Failed(reason),
                    ) => Confirmation::Held(reason),
                    (_, outcome) => outcome,
                };
            }
            if drained {
                root.pending = false;
            }
            if !settled || root.confirmation != Confirmation::Idle || root.pending {
                self.confirm_after
                    .insert(campaign.to_owned(), deadline(stint));
            } else {
                self.confirm_after.remove(campaign);
            }
            self.save()?;
        }
        self.write_health();
        Ok(())
    }

    fn write_health(&mut self) -> bool {
        let uploads = (!self.upload_errors.is_empty()).then(|| self.upload_errors.join("; "));
        let root = self.current();
        let current = root.map(Root::campaign);
        let held: Vec<String> = self
            .state
            .roots
            .iter()
            .filter(|(campaign, other)| {
                other.instance == self.instance
                    && Some(*campaign) != current.as_ref()
                    && matches!(other.confirmation, Confirmation::Held(_))
            })
            .map(|(campaign, _)| campaign.clone())
            .collect();
        let confirming = self
            .confirm
            .as_ref()
            .map(|confirming| confirming.campaign.clone());
        let health = Health {
            format: Some(1),
            written: Some(host::now_s()),
            instance: Some(self.instance.clone()),
            build: root.map(|root| root.build.clone()),
            root: current.clone(),
            assignment: self.state.assignment.clone(),
            assignment_error: self.assignment_error(),
            upload_error: both(self.record_error.as_deref(), uploads.as_deref()),
            fetch_error: both(
                self.fetch_error.as_deref(),
                self.fetch_waits.as_ref().map(|(_, note)| note.as_str()),
            ),
            cleanup_error: self.cleanup_error.clone(),
            stint: root.map(|root| root.stints),
            stint_seconds: self.stint_seconds(),
            phase: Some(self.phase.name().to_owned()),
            reason: self.reason.clone(),
            sweep_overdue: Some(self.sweep_due.is_some_and(|due| Instant::now() >= due)),
            exits: Some(self.exits.clone()),
            alarm: root.map(|root| root.alarm),
            confirmation: root.map(|root| {
                if confirming.is_some()
                    && confirming == current
                    && root.confirmation == Confirmation::Idle
                {
                    "running".to_owned()
                } else {
                    root.confirmation.name().to_owned()
                }
            }),
            confirmation_reason: root
                .and_then(|root| root.confirmation.reason().map(str::to_owned)),
            confirming,
            confirm_exit_root: self.confirm_exit_root.clone(),
            held_roots: Some(held.len() as u64),
            held_root_names: Some(held.into_iter().take(HELD_NAMES).collect()),
            share_stint: self.sample.as_ref().map(|sample| sample.stint),
            stint_cpu_usec: self.sample.as_ref().map(|sample| sample.cpu),
            stint_capacity_usec: self.sample.as_ref().map(|sample| sample.capacity),
            cpu_usec: root.map(|root| root.cpu_usec),
            capacity_usec: root.map(|root| root.capacity_usec),
        };
        let saved = health::save(&self.options.state, &health);
        if let Err(error) = &saved {
            eprintln!("sim-host run: {error}");
        }
        self.health_written = Some(Instant::now());
        saved.is_ok()
    }

    fn final_upload(&mut self, until: Instant) {
        let mut input = pass::Input {
            bucket: self.bucket.halted_by(Halt::At(until)),
            state: self.options.state.clone(),
            instance: self.instance.clone(),
            roots: self.state.roots.clone(),
            current: self.state.current.clone(),
            assigned: None,
            confirming: None,
            observed: self.observed.take(),
            at_rest: true,
            stint_seconds: self.stint_seconds(),
        };
        let output = pass::pass(&mut input);
        self.record_uploads(&output, &BTreeSet::new());
    }

    fn settle(&mut self) -> Instant {
        self.fetch_waits = None;
        if let Some(mut confirming) = self.confirm.take() {
            confirming.child.terminate();
            if let Some(code) = confirming.child.stop()
                && let Err(error) = self.finish_confirm(&confirming, code)
            {
                eprintln!("sim-host run: {error}");
            }
        }
        if let Some(passing) = self.pass.take() {
            let _ = passing.handle.join();
        }
        if let Some(docs) = self.docs.take() {
            let _ = docs.join();
        }
        if let Some(fetching) = self.fetch.take()
            && matches!(fetching.handle.join(), Ok(Ok(())))
            && self
                .current()
                .is_some_and(|root| root.build == fetching.commit.build)
        {
            self.observed = None;
        }
        if let Some(probing) = self.probe.take() {
            let _ = probing.handle.join();
        }
        if let Some(record) = self.record.take() {
            let _ = record.join();
        }
        let (snapshots, until) = stop_deadlines(Instant::now());
        self.final_upload(snapshots);
        until
    }

    fn stop(&mut self, error: Option<String>) {
        let until = self.settle();
        self.phase = Phase::Stopped;
        self.reason = error;
        self.record_error = None;
        if !self.write_health() {
            return;
        }
        let bucket = self.bucket.halted_by(Halt::At(until));
        if let Err(error) = health::upload(&bucket, &self.options.state, &self.instance) {
            eprintln!("sim-host run: {error}");
            self.record_error = Some(error);
            self.write_health();
        }
    }

    fn start_record(&mut self) {
        if !self.record_due() || !self.write_health() {
            return;
        }
        self.record_started = Some((Instant::now(), self.stint_seconds()));
        let bucket = self.bucket.clone();
        let state = self.options.state.clone();
        let instance = self.instance.clone();
        self.record = Some(std::thread::spawn(move || {
            health::upload(&bucket, &state, &instance)
        }));
    }

    /// When unassigned, the period is `IDLE / 2`. After the prior upload
    /// is collected, a changed stint length makes the next upload due; a
    /// stop request makes `record_due` return `false`.
    fn record_due(&self) -> bool {
        let stint = self.stint_seconds();
        let paced = match self.record_stored {
            Some(stored) if stored != stint => stored
                .map_or(IDLE, Duration::from_secs)
                .min(self.stint_length()),
            _ => self.stint_length(),
        };
        self.record.is_none()
            && !signal::stopping()
            && self.record_started.is_none_or(|(started, started_stint)| {
                started_stint != stint || started.elapsed() >= record_period(paced)
            })
    }

    fn poll_record(&mut self) {
        if !self.record.as_ref().is_some_and(JoinHandle::is_finished) {
            return;
        }
        let uploaded = self
            .record
            .take()
            .expect("a finished upload")
            .join()
            .unwrap_or_else(|_| Err("the upload of the record panicked".to_owned()));
        match uploaded {
            Ok(()) => {
                self.record_stored = self.record_started.map(|(_, stint)| stint);
                if self.record_error.take().is_some() {
                    self.record_started = None;
                }
            }
            Err(error) if signal::stopping() => drop(error),
            Err(error) => self.record_error = Some(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;
    use std::time::{Duration, Instant};

    use super::{
        Probing, Report, Runner, Usage, backlog_only, record_period, report, retry_wait,
        stop_deadlines, used,
    };
    use crate::assignment::{Assignment, Document};
    use crate::build::{self, Commit};
    use crate::cgroup::Layout;
    use crate::cli::{Host, Run};
    use crate::health::{Health, Phase};
    use crate::probe::{Pair, Verdict};
    use crate::state::{Confirmation, Retry, Root, State};
    use crate::store::Bucket;

    const INSTANCE: &str = "i-0123abcd";

    fn runner(state: &Path) -> Runner {
        Runner {
            options: Run {
                state: state.to_owned(),
                disk_reserve: 0,
                system_memory: 0,
                host: Host {
                    bucket: "bucket".into(),
                    cgroup: None,
                    confirm_slots: 1,
                    system_cores: 0,
                },
            },
            bucket: Bucket::new("bucket"),
            instance: INSTANCE.to_owned(),
            layout: Layout::of(&state.join("cgroup")),
            state: State {
                format: 1,
                ..State::default()
            },
            latest: None,
            fetched: None,
            assignment: None,
            copy_error: None,
            read_error: None,
            upload_errors: Vec::new(),
            fetch_error: None,
            cleanup_error: None,
            pass: None,
            docs: None,
            fetch: None,
            fetch_after: None,
            fetch_waits: None,
            probed: BTreeMap::new(),
            probe: None,
            probe_after: None,
            adopted: false,
            observed: None,
            confirmed_since: BTreeSet::new(),
            confirm: None,
            confirm_after: BTreeMap::new(),
            lines: BTreeMap::new(),
            earlier_cursor: None,
            last_confirmed: None,
            confirm_exit_root: None,
            exits: BTreeMap::new(),
            phase: Phase::Sweeping,
            reason: None,
            sample: None,
            sweep_due: None,
            health_written: None,
            record: None,
            record_started: None,
            record_stored: None,
            record_error: None,
        }
    }

    fn unconfirmed_root(runner: &mut Runner, nonce: &str) -> String {
        let state = runner.options.state.clone();
        let build = crate::file::sha256(b"b");
        let archive = build::archive(&state, &build);
        crate::file::private_dir(&archive).expect("the archive directory");
        crate::file::replace(&archive.join("build"), b"b").expect("the build record");
        crate::file::binary(&build::campaign(&state, &build), b"c");
        let commit = Commit {
            format: 1,
            commit: "a".repeat(40),
            build: build.clone(),
            campaign: crate::file::sha256(b"c"),
        };
        let record = serde_json::to_vec(&commit).expect("the commit record");
        crate::file::replace(&build::record(&state, &build), &record).expect("the commit record");
        let root = Root {
            name: "sim".into(),
            instance: INSTANCE.into(),
            nonce: nonce.repeat(16),
            build,
            counts: BTreeMap::new(),
            confirm_slots: 1,
            stints: 1,
            failures: 0,
            cpu_usec: 0,
            capacity_usec: 0,
            alarm: false,
            confirmation: Confirmation::Idle,
            pending: false,
            retry: None,
            deleting: false,
        };
        let campaign = root.campaign();
        let dir = crate::state::roots(&state).join(&campaign);
        crate::file::private_dir(&dir).expect("the root directory");
        std::fs::write(dir.join("suspects.jsonl"), "{}\n").expect("a suspect line");
        runner.state.roots.insert(campaign.clone(), root);
        campaign
    }

    #[test]
    fn earlier_roots_take_turns_between_confirms_of_the_current_root() {
        let dir = crate::file::scratch("turns");
        let mut runner = runner(&dir);
        let first = unconfirmed_root(&mut runner, "00");
        let second = unconfirmed_root(&mut runner, "11");
        let current = unconfirmed_root(&mut runner, "22");
        runner.state.current = Some(current.clone());
        let mut confirms = Vec::new();
        for _ in 0..6 {
            let campaign = runner.next_confirm().expect("a root wants a confirm");
            // Setting `last_confirmed` models a started confirmation before
            // the next poll.
            runner.last_confirmed = Some(campaign.clone());
            confirms.push(campaign);
        }
        assert_eq!(
            confirms,
            [&current, &first, &current, &second, &current, &first].map(String::as_str)
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_failed_confirmation_is_retried_without_queued_jobs_or_a_new_line() {
        let dir = crate::file::scratch("failed-retry");
        let mut runner = runner(&dir);
        let campaign = unconfirmed_root(&mut runner, "00");
        let confirm = crate::state::roots(&dir).join(&campaign).join("confirm");
        crate::file::private_dir(&confirm).expect("the confirm directory");
        crate::file::replace(&confirm.join("confirmed"), b"1").expect("the cursor");
        assert!(!runner.wants_confirm(&campaign), "an idle root is settled");
        let root = runner.state.roots.get_mut(&campaign).expect("the root");
        root.confirmation = Confirmation::Failed("the archive was missing".into());
        assert!(runner.wants_confirm(&campaign));
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// A confirm that cannot start is due again one stint behind the failure,
    /// by the deadline that the runner keeps on its monotonic clock, for the
    /// current root and for an earlier one. The failure lies inside the first
    /// poll, so the deadline lies between the readings around that poll, each a
    /// stint later. The failed root wants no confirm a nanosecond ahead of the
    /// deadline, keeps the deadline there, and wants one at it. A poll with the
    /// whole stint left starts none, and a poll behind the deadline starts one.
    #[test]
    fn a_confirm_that_cannot_start_is_due_again_one_stint_behind_the_failure() {
        let stint = Duration::from_secs(86_400);
        for current in [true, false] {
            let dir = crate::file::scratch("confirm-deadline");
            let mut runner = runner(&dir);
            let campaign = unconfirmed_root(&mut runner, "00");
            runner.state.current = current.then(|| campaign.clone());
            assign(&mut runner, stint.as_secs());
            // The record's last upload counts as started far ahead of now, so
            // no poll starts one.
            let far = Duration::from_secs(crate::assignment::SECONDS_MAX);
            runner.record_started = Some((Instant::now() + far, runner.stint_seconds()));
            let build = runner.state.roots[&campaign].build.clone();
            let (program, text) = (build::campaign(&dir, &build), "#!/bin/sh\n");
            let commit = Commit {
                campaign: crate::file::sha256(text.as_bytes()),
                ..build::verify_recorded(&dir, &build).expect("the build's record")
            };
            std::fs::remove_file(&program).expect("the fixture's binary");
            crate::file::script(&program, text);
            let record = serde_json::to_vec(&commit).expect("the commit record");
            crate::file::replace(&build::record(&dir, &build), &record).expect("the commit record");
            crate::file::private_dir(&runner.layout.confirm).expect("the confirmation cgroups");
            let blocked = super::logs(&dir).join("confirm.out");
            crate::file::private_dir(&blocked).expect("a directory at the log");
            // Whether a poll starts a confirm, whose child has ended by then.
            let starts = |runner: &mut Runner| {
                let polled = runner.tick();
                let started = runner.confirm.take();
                let started = started.map(|mut confirming| confirming.child.stop());
                polled.expect("the poll");
                started.is_some()
            };

            let before = Instant::now();
            let started = starts(&mut runner);
            let after = Instant::now();
            let confirmation = &runner.state.roots[&campaign].confirmation;
            assert!(
                !started
                    && matches!(
                        confirmation,
                        Confirmation::Failed(reason) if reason.contains("did not start")
                    ),
                "current {current}: {confirmation:?}"
            );
            let due = runner.confirm_after[&campaign];
            assert!(
                (before + stint..=after + stint).contains(&due),
                "current {current}: the next start is due {:?} after the poll that failed began, \
                 which took {:?}",
                due - before,
                after - before
            );
            let ahead = due - Duration::from_nanos(1);
            assert_eq!(
                (
                    runner.wants_confirm_at(&campaign, ahead),
                    runner.confirm_after.get(&campaign)
                ),
                (false, Some(&due)),
                "current {current}: a nanosecond ahead of the deadline"
            );
            assert!(
                runner.wants_confirm_at(&campaign, due),
                "current {current}: at the deadline"
            );

            std::fs::remove_dir(&blocked).expect("the log path is restored");
            let started = starts(&mut runner);
            assert_eq!(
                (started, runner.confirm_after.get(&campaign)),
                (false, Some(&due)),
                "current {current}: a poll with the whole stint left"
            );
            runner.confirm_after.insert(campaign, Instant::now());
            assert!(
                starts(&mut runner),
                "current {current}: no confirm started behind the deadline"
            );
            std::fs::remove_dir_all(&dir).expect("cleanup");
        }
    }

    /// The health record the state directory `state` holds.
    fn health_record(state: &Path) -> Health {
        let bytes = crate::file::read(&crate::health::path(state), crate::health::BOUND)
            .expect("the record reads")
            .expect("the record exists");
        serde_json::from_slice(&bytes).expect("the record parses")
    }

    /// A helper thread that has returned `value`, as a poll finds one whose
    /// work ended.
    fn finished<T: Send + 'static>(value: T) -> std::thread::JoinHandle<T> {
        let handle = std::thread::spawn(move || value);
        while !handle.is_finished() {
            std::thread::yield_now();
        }
        handle
    }

    fn passing(
        handle: std::thread::JoinHandle<crate::pass::Output>,
        builds: &[&str],
    ) -> super::Passing {
        super::Passing {
            builds: builds.iter().map(|build| (*build).to_owned()).collect(),
            left: BTreeSet::new(),
            handle,
        }
    }

    fn document(profiles: Vec<String>) -> Document {
        Document {
            format: 1,
            name: "sim".into(),
            profiles,
            counts: BTreeMap::new(),
            batch: 30,
            wall: 600,
            memory: 1 << 30,
            processes: 64,
            stint: 600,
        }
    }

    fn assign(runner: &mut Runner, stint: u64) {
        runner.assignment = Some(crate::assignment::Assignment {
            document: Document {
                format: 1,
                name: "sim".into(),
                profiles: vec!["a".into()],
                counts: BTreeMap::new(),
                batch: 30,
                wall: 600,
                memory: 1 << 30,
                processes: 64,
                stint,
            },
            commit: Commit {
                format: 1,
                commit: "a".repeat(40),
                build: crate::file::sha256(b"b"),
                campaign: crate::file::sha256(b"c"),
            },
        });
    }

    /// An upload starts within half a stint length and within 300 seconds
    /// of the last when the tick runs on time, and at once after a change
    /// of the stint length in force.
    #[test]
    fn the_record_is_uploaded_every_half_stint_and_every_300_seconds() {
        for (stint, period) in [(2, 900), (60, 29_900), (600, 299_900), (3_600, 299_900)] {
            assert_eq!(
                record_period(Duration::from_secs(stint)),
                Duration::from_millis(period),
                "{stint}"
            );
        }
        let dir = crate::file::scratch("record-due");
        let mut runner = runner(&dir);
        let ago = |seconds: u64| {
            Instant::now()
                .checked_sub(Duration::from_secs(seconds))
                .expect("a past instant")
        };
        assert!(runner.record_due(), "the first upload");
        runner.record_started = Some((ago(29), None));
        assert!(!runner.record_due(), "unassigned, before 30 seconds");
        runner.record_started = Some((ago(30), None));
        assert!(runner.record_due(), "unassigned, at 30 seconds");
        assign(&mut runner, 3_600);
        runner.record_started = Some((ago(299), Some(3_600)));
        assert!(!runner.record_due(), "a long stint, before 300 seconds");
        runner.record_started = Some((ago(300), Some(3_600)));
        assert!(runner.record_due(), "a long stint, at 300 seconds");
        for earlier in [None, Some(2)] {
            runner.record_started = Some((Instant::now(), earlier));
            assert!(
                runner.record_due(),
                "after the stint changed from {earlier:?}"
            );
        }
        runner.record_started = Some((ago(2), Some(3_600)));
        runner.record_stored = Some(Some(2));
        assert!(
            runner.record_due(),
            "a retry under a raised stint is paced by the stint the bucket's record states"
        );
        runner.record_stored = Some(None);
        assert!(
            !runner.record_due(),
            "a stored unassigned record paces at 30 seconds"
        );
        runner.record_started = Some((ago(30), Some(3_600)));
        assert!(runner.record_due());
        runner.record_stored = Some(Some(3_600));
        assert!(!runner.record_due(), "the stored stint is the one in force");
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// The snapshots of a stop end 15 seconds before the stopped record's
    /// put, and both end within the 120 seconds of the final wait.
    #[test]
    fn the_stopped_record_keeps_the_last_15_seconds_of_the_final_wait() {
        let start = Instant::now();
        let (snapshots, record) = stop_deadlines(start);
        assert_eq!(record - start, Duration::from_secs(120));
        assert_eq!(record - snapshots, Duration::from_secs(15));
    }

    /// A successful upload that clears an earlier error makes the next
    /// upload due at once, so the stored record stops naming the error; a
    /// success with no earlier error leaves the period in force.
    #[test]
    fn an_upload_that_clears_an_error_is_followed_at_once() {
        let dir = crate::file::scratch("record-rearm");
        let mut runner = runner(&dir);
        for (error, due) in [(Some("hosts/x: refused"), true), (None, false)] {
            runner.record_error = error.map(str::to_owned);
            runner.record_started = Some((Instant::now(), None));
            let upload = std::thread::spawn(|| Ok(()));
            while !upload.is_finished() {
                std::thread::yield_now();
            }
            runner.record = Some(upload);
            runner.poll_record();
            assert_eq!(runner.record_error, None);
            assert_eq!(runner.record_stored, Some(None));
            assert_eq!(runner.record_due(), due, "{error:?}");
        }
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// The saved `upload_error` names a failed record upload while store
    /// passes succeed or fail, and the cut to the text bound keeps it.
    #[test]
    fn a_store_pass_leaves_the_record_error_named() {
        let dir = crate::file::scratch("record-error");
        let mut runner = runner(&dir);
        let record = "hosts/i-0123abcd/health.json: refused";
        runner.record_error = Some(record.to_owned());
        let saved = |runner: &mut Runner, errors: Vec<String>| {
            runner.record_uploads(
                &crate::pass::Output {
                    errors,
                    deletable: Vec::new(),
                },
                &BTreeSet::new(),
            );
            runner.write_health();
            health_record(&dir).upload_error.unwrap_or_default()
        };
        assert_eq!(saved(&mut runner, Vec::new()), record);
        let roots = "roots/sim/status.json: refused".to_owned();
        let both = saved(&mut runner, vec![roots.clone()]);
        assert!(both.contains(record) && both.contains(&roots), "{both}");
        let long = "r".repeat(crate::health::TEXT_MAX + 1);
        assert!(saved(&mut runner, vec![long]).starts_with(record));
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_linked_list_starts_no_confirm_and_an_unreadable_one_starts_one() {
        let dir = crate::file::scratch("linked-list");
        let mut runner = runner(&dir);
        let campaign = unconfirmed_root(&mut runner, "00");
        let list = crate::state::roots(&dir)
            .join(&campaign)
            .join("suspects.jsonl");
        let outside = dir.join("outside");
        std::fs::write(&outside, "{}\n").expect("a list outside the root");
        std::fs::remove_file(&list).expect("the list");
        std::os::unix::fs::symlink(&outside, &list).expect("a link");
        for _ in 0..3 {
            assert!(!runner.wants_confirm(&campaign), "a linked list");
        }
        std::fs::remove_file(&list).expect("the link");
        std::fs::create_dir(&list).expect("a directory at the list");
        assert!(runner.wants_confirm(&campaign), "an unreadable list");
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_refused_cursor_starts_no_confirm_for_a_new_line_or_a_pending_root() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = crate::file::scratch("refused-cursor");
        let mut runner = runner(&dir);
        let campaign = unconfirmed_root(&mut runner, "00");
        let confirm = crate::state::roots(&dir).join(&campaign).join("confirm");
        crate::file::private_dir(&confirm).expect("the confirm directory");
        let cursor = confirm.join("confirmed");
        crate::file::replace(&cursor, b"0").expect("the cursor");
        assert!(runner.wants_confirm(&campaign), "a line past the cursor");
        std::fs::set_permissions(&cursor, std::fs::Permissions::from_mode(0o620))
            .expect("a cursor its group can write");
        for _ in 0..3 {
            assert!(
                !runner.wants_confirm(&campaign),
                "a line past a cursor its group can write starts a confirm, which rewrites it"
            );
        }
        runner
            .state
            .roots
            .get_mut(&campaign)
            .expect("the root")
            .pending = true;
        assert!(runner.wants_confirm(&campaign), "a root with queued jobs");
        runner
            .start_confirm(&campaign)
            .expect("the refusal is recorded");
        assert!(runner.confirm.is_none(), "a confirm started");
        assert_eq!(
            runner.state.roots[&campaign].confirmation,
            Confirmation::Failed(format!(
                "{} is writable by its group or other users",
                cursor.display()
            ))
        );
        let mode = std::fs::metadata(&cursor)
            .expect("the cursor")
            .permissions()
            .mode();
        assert_eq!(
            (std::fs::read(&cursor).expect("the cursor"), mode & 0o7777),
            (b"0".to_vec(), 0o620),
            "the cursor changed"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_list_behind_a_refused_root_leaves_the_roots_line_count_as_it_was() {
        let dir = crate::file::scratch("refused-root-scan");
        let mut runner = runner(&dir);
        let campaign = unconfirmed_root(&mut runner, "00");
        let root = crate::state::roots(&dir).join(&campaign);
        let other = dir.join("other");
        for (tree, list) in [(&root, "{}\n{}\n"), (&other, "{\"a\"}\n")] {
            crate::file::private_dir(&tree.join("confirm")).expect("the confirm directory");
            std::fs::write(tree.join("suspects.jsonl"), list).expect("six bytes of lines");
            crate::file::replace(&tree.join("confirm/confirmed"), b"1").expect("the cursor");
        }
        let kept = dir.join("kept");
        std::fs::rename(&root, &kept).expect("the root moves aside");
        std::os::unix::fs::symlink(&other, &root).expect("a link at the root");
        assert!(
            !runner.wants_confirm(&campaign),
            "a root behind a link, whose cursor is refused"
        );
        std::fs::remove_file(&root).expect("the link");
        std::fs::rename(&kept, &root).expect("the root returns");
        assert!(
            runner.wants_confirm(&campaign),
            "the one line counted through the link stands for the root's two lines"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_linked_list_under_a_root_with_queued_jobs_records_failed_and_starts_no_confirm() {
        let dir = crate::file::scratch("linked-list-pending");
        let mut runner = runner(&dir);
        let campaign = unconfirmed_root(&mut runner, "00");
        let list = crate::state::roots(&dir)
            .join(&campaign)
            .join("suspects.jsonl");
        let outside = dir.join("outside");
        std::fs::write(&outside, "{}\n{}\n").expect("a list outside the root");
        std::fs::remove_file(&list).expect("the list");
        std::os::unix::fs::symlink(&outside, &list).expect("a link");
        runner
            .state
            .roots
            .get_mut(&campaign)
            .expect("the root")
            .pending = true;
        assert!(runner.wants_confirm(&campaign), "a root with queued jobs");
        let started = |runner: &mut Runner| {
            runner
                .start_confirm(&campaign)
                .expect("the outcome is recorded");
            assert!(runner.confirm.is_none(), "a confirm started");
            match &runner.state.roots[&campaign].confirmation {
                Confirmation::Failed(reason) => reason.clone(),
                other => panic!("the confirmation is {other:?}"),
            }
        };
        assert_eq!(
            started(&mut runner),
            format!("{} is a symbolic link", list.display()),
            "a launcher that follows the link counts the linked list into this root's cursor"
        );
        std::fs::remove_file(&list).expect("the link");
        let absent = started(&mut runner);
        assert!(
            absent.starts_with("the confirmation cgroup: "),
            "the start ended ahead of the confirmation cgroup for an absent list: {absent}"
        );
        std::fs::create_dir(&list).expect("a directory at the list");
        let unreadable = started(&mut runner);
        assert!(
            unreadable.starts_with("the confirmation cgroup: "),
            "the start ended ahead of the confirmation cgroup for a directory at the list: \
             {unreadable}"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn cpu_is_measured_only_from_two_readings_of_one_counter() {
        assert_eq!(used(Usage::Absent, Usage::Absent), Some(0));
        assert_eq!(used(Usage::Absent, Usage::Value(7)), Some(7));
        assert_eq!(used(Usage::Value(5), Usage::Value(12)), Some(7));
        assert_eq!(used(Usage::Value(12), Usage::Value(5)), None);
        assert_eq!(used(Usage::Value(5), Usage::Absent), None);
        assert_eq!(used(Usage::Unknown, Usage::Value(5)), None);
        assert_eq!(used(Usage::Value(5), Usage::Unknown), None);
    }

    #[test]
    fn a_retry_waits_its_remainder_on_one_boot_and_a_full_stint_after_a_reboot() {
        let retry = |until_ms| Retry {
            boot: "a".into(),
            until_ms,
        };
        assert_eq!(retry_wait(None, "a", 50, 1_000), (0, None));
        assert_eq!(retry_wait(Some(&retry(400)), "a", 100, 1_000), (300, None));
        assert_eq!(retry_wait(Some(&retry(100)), "a", 100, 1_000), (0, None));
        assert_eq!(retry_wait(Some(&retry(50)), "a", 100, 1_000), (0, None));
        let cut = Retry {
            boot: "a".into(),
            until_ms: 1_100,
        };
        assert_eq!(
            retry_wait(Some(&retry(u64::MAX)), "a", 100, 1_000),
            (1_000, Some(cut))
        );
        let rebooted = Retry {
            boot: "b".into(),
            until_ms: 1_005,
        };
        assert_eq!(
            retry_wait(Some(&retry(10)), "b", 5, 1_000),
            (1_000, Some(rebooted))
        );
    }

    #[test]
    fn only_a_report_held_by_backlog_alone_is_a_backlog() {
        let hold = "backlog holds 64 failure pins without a resolved disposition at limit 64; \
                    dispose findings or raise backlog";
        let report_of = |refusals: &[&str], rejections: &[&str]| Report {
            dispatch: Some("held".into()),
            refusals: Some(refusals.iter().map(|text| (*text).to_owned()).collect()),
            rejections: Some(rejections.iter().map(|text| (*text).to_owned()).collect()),
        };
        assert!(backlog_only(Some(&report_of(&[hold], &[])), Some("")));
        assert!(backlog_only(Some(&report_of(&[hold, hold], &[])), Some("")));
        assert!(!backlog_only(
            Some(&report_of(&[hold, "custody holds"], &[])),
            Some("")
        ));
        assert!(!backlog_only(
            Some(&report_of(&[hold], &["a rejection"])),
            Some("")
        ));
        assert!(!backlog_only(
            Some(&report_of(&[], &[])),
            Some("raise backlog")
        ));
        assert!(!backlog_only(
            Some(&report_of(&[hold], &[])),
            Some(&format!("{hold}; omitted refusals: 3"))
        ));
        assert!(!backlog_only(Some(&Report::default()), Some("")));
        assert!(!backlog_only(Some(&report_of(&[hold], &[])), None));
        assert!(!backlog_only(None, Some(hold)));
    }

    #[test]
    fn a_report_longer_than_a_log_tail_parses_and_a_cut_one_does_not() {
        let dir = crate::file::scratch("report");
        let path = dir.join("confirm.out");
        let findings = "f".repeat(256 << 10);
        let text = serde_json::json!({
            super::DISPATCH: super::QUEUE_EMPTY, "refusals": [], "rejections": [],
            "findings": {"rows": [findings]},
        })
        .to_string();
        std::fs::write(&path, format!("{text}\n")).expect("a report");
        let parsed = report(&path).expect("it parses");
        assert_eq!(parsed.dispatch.as_deref(), Some(super::QUEUE_EMPTY));
        assert_eq!(parsed.refusals, Some(Vec::new()));
        std::fs::write(&path, &text[..text.len() / 2]).expect("a cut report");
        assert!(report(&path).is_none());
        std::fs::write(&path, "").expect("no report");
        assert!(report(&path).is_none());
        let padded = |length: u64| {
            let mut bytes = format!("{text}\n").into_bytes();
            bytes.resize(usize::try_from(length).expect("a length"), b' ');
            std::fs::write(&path, bytes).expect("a padded report");
        };
        padded(super::REPORT_MAX);
        assert!(report(&path).is_some(), "a report at the bound");
        padded(super::REPORT_MAX + 1);
        assert!(report(&path).is_none(), "a report past the bound");
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_sweep_is_due_after_its_stint_its_wall_limit_and_the_grace() {
        let document = Document {
            format: 1,
            name: "sim".into(),
            profiles: vec!["a".into()],
            counts: BTreeMap::new(),
            batch: 30,
            wall: 600,
            memory: 1 << 30,
            processes: 64,
            stint: 3_600,
        };
        assert_eq!(
            super::sweep_limit(&document),
            Duration::from_secs(3_600 + 600 + 300)
        );
        let longest = Document {
            wall: crate::assignment::SECONDS_MAX,
            stint: crate::assignment::SECONDS_MAX,
            ..document
        };
        assert_eq!(
            super::sweep_limit(&longest),
            Duration::from_secs(2 * crate::assignment::SECONDS_MAX + 300)
        );
    }

    #[test]
    fn a_copies_directory_that_cannot_be_listed_is_named_under_cleanup_error() {
        let dir = crate::file::scratch("copies-listing");
        let mut runner = runner(&dir);
        runner.state.assignment = Some(crate::file::sha256(b"copy"));
        let copies = crate::state::assignments(&dir);
        std::fs::write(&copies, "").expect("a file in place of the directory");
        runner.finish_deletions().expect("the pass ends");
        let error = runner.cleanup_error.clone().unwrap_or_default();
        assert!(error.contains(&copies.display().to_string()), "{error:?}");
        std::fs::remove_file(&copies).expect("the file is removed");
        crate::file::private_dir(&copies).expect("the directory");
        runner.finish_deletions().expect("the pass ends");
        assert_eq!(runner.cleanup_error, None);
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_linked_builds_directory_is_named_under_cleanup_error_and_keeps_its_entries() {
        let dir = crate::file::scratch("builds-linked-cleanup");
        let mut runner = runner(&dir);
        runner.latest = Some((
            document(vec!["a".into()]),
            Commit {
                format: 1,
                commit: "a".repeat(40),
                build: crate::file::sha256(b"the named build"),
                campaign: crate::file::sha256(b"c"),
            },
        ));
        let outside = dir.join("outside");
        let entries = [
            format!(".fetch-{}", crate::file::sha256(b"a fetch")),
            crate::file::sha256(b"a build that no root names"),
            ".trash-left".to_owned(),
        ];
        for entry in &entries {
            crate::file::private_dir(&outside.join(entry)).expect("an entry outside");
        }
        let builds = build::builds(&dir);
        std::os::unix::fs::symlink(&outside, &builds).expect("a link at builds");
        runner.finish_deletions().expect("the pass ends");
        let error = runner.cleanup_error.clone().unwrap_or_default();
        assert!(
            error.starts_with(&format!("{}: ", builds.display())),
            "{error:?}"
        );
        for entry in &entries {
            assert!(
                outside.join(entry).is_dir(),
                "the pass removed {entry} through the link"
            );
        }
        std::fs::remove_file(&builds).expect("the link leaves");
        std::fs::rename(&outside, &builds).expect("a directory at builds");
        let mode = |mode| {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&builds, std::fs::Permissions::from_mode(mode))
                .expect("the mode");
        };
        mode(0o770);
        runner.finish_deletions().expect("the pass ends");
        let error = runner.cleanup_error.clone().unwrap_or_default();
        assert!(
            error.ends_with("is writable by its group or other users"),
            "{error:?}"
        );
        for entry in &entries {
            assert!(
                builds.join(entry).is_dir(),
                "the pass removed {entry} under a builds directory its group can write"
            );
        }
        mode(0o700);
        runner.finish_deletions().expect("the pass ends");
        assert_eq!(runner.cleanup_error, None);
        for entry in &entries {
            assert!(!builds.join(entry).exists(), "{entry} stays");
        }
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn an_old_copy_is_removed_and_a_directory_under_a_copys_name_stays() {
        let dir = crate::file::scratch("copies-kinds");
        let mut runner = runner(&dir);
        let kept = crate::file::sha256(b"kept");
        runner.state.assignment = Some(kept.clone());
        let copies = crate::state::assignments(&dir);
        crate::file::private_dir(&copies).expect("the copies");
        std::fs::write(copies.join(format!("{kept}.json")), "kept").expect("the kept copy");
        let old = copies.join(format!("{}.json", crate::file::sha256(b"old")));
        std::fs::write(&old, "old").expect("an old copy");
        let staged = copies.join(format!(".{}.json.staged", crate::file::sha256(b"staged")));
        std::fs::write(&staged, "staged").expect("a staged copy");
        let named = copies.join(format!("{}.json", crate::file::sha256(b"dir")));
        std::fs::create_dir(&named).expect("a directory under a copy's name");
        std::fs::write(named.join("sentinel"), "x").expect("a sentinel");
        runner.finish_deletions().expect("the pass ends");
        assert!(!old.exists() && !staged.exists(), "old copies are removed");
        assert!(
            copies.join(format!("{kept}.json")).exists(),
            "the kept copy stays"
        );
        assert_eq!(
            std::fs::read(named.join("sentinel")).expect("the sentinel"),
            b"x"
        );
        let error = runner.cleanup_error.clone().unwrap_or_default();
        assert!(error.contains(&named.display().to_string()), "{error:?}");
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_marked_root_path_that_is_no_directory_is_removed_by_itself() {
        for kind in ["link", "file", "fifo"] {
            let dir = crate::file::scratch(&format!("marked-{kind}"));
            let mut runner = runner(&dir);
            let campaign = unconfirmed_root(&mut runner, "00");
            runner
                .state
                .roots
                .get_mut(&campaign)
                .expect("the root")
                .deleting = true;
            crate::file::private_dir(&crate::snapshot::uploads(&dir)).expect("the uploads");
            let root = crate::state::roots(&dir).join(&campaign);
            std::fs::remove_dir_all(&root).expect("the root directory is removed");
            let sentinel = dir.join("sentinel");
            std::fs::create_dir(&sentinel).expect("a sentinel directory");
            std::fs::write(sentinel.join("file"), b"x").expect("a sentinel file");
            match kind {
                "link" => std::os::unix::fs::symlink(&sentinel, &root).expect("a link"),
                "file" => std::fs::write(&root, b"").expect("a file"),
                _ => {
                    let name = std::ffi::CString::new(root.as_os_str().as_encoded_bytes())
                        .expect("a path");
                    // SAFETY: `name` is a NUL-terminated path.
                    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
                }
            }
            runner.finish_deletions().expect("the pass ends");
            assert!(
                !crate::file::exists(&root).expect("the path is read"),
                "{kind}"
            );
            assert_eq!(
                std::fs::read(sentinel.join("file")).expect("the sentinel"),
                b"x"
            );
            assert!(!runner.state.roots.contains_key(&campaign), "{kind}");
            assert_eq!(runner.cleanup_error, None, "{kind}");
            let saved = crate::state::load(&dir).expect("state.json");
            assert!(!saved.roots.contains_key(&campaign), "{kind}");
            std::fs::remove_dir_all(&dir).expect("cleanup");
        }
    }

    #[test]
    fn a_marked_root_stays_while_another_holder_has_its_lock() {
        let dir = crate::file::scratch("held-root");
        let mut runner = runner(&dir);
        let campaign = unconfirmed_root(&mut runner, "00");
        runner
            .state
            .roots
            .get_mut(&campaign)
            .expect("the root")
            .deleting = true;
        let root = crate::state::roots(&dir).join(&campaign);
        crate::file::private_dir(&crate::snapshot::uploads(&dir)).expect("the uploads directory");
        let holder = crate::file::lock_dir(&root)
            .expect("the lock is free")
            .expect("the root directory");
        runner.finish_deletions().expect("the pass ends");
        assert!(root.join("suspects.jsonl").exists(), "the held root stays");
        assert!(runner.state.roots[&campaign].deleting);
        let error = runner.cleanup_error.clone().unwrap_or_default();
        assert!(error.contains(&campaign), "{error:?}");
        // A child another test thread forks keeps a copy of this descriptor
        // until it execs, so the lock is released explicitly.
        holder.unlock().expect("the lock is released");
        drop(holder);
        runner.finish_deletions().expect("the pass ends");
        assert!(!root.exists(), "the released root is removed");
        assert!(!runner.state.roots.contains_key(&campaign));
        assert_eq!(runner.cleanup_error, None);
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_current_root_that_cannot_be_checked_is_observed_as_an_error() {
        let dir = crate::file::scratch("observe-error");
        let mut runner = runner(&dir);
        let campaign = unconfirmed_root(&mut runner, "00");
        runner.state.current = Some(campaign.clone());
        let root = crate::state::roots(&dir).join(&campaign);
        std::fs::remove_dir_all(&root).expect("the root directory is removed");
        std::fs::write(&root, "").expect("a file in place of the root");
        runner.observe_current();
        let error = match &runner.observed {
            Some(Err(error)) => error.clone(),
            other => panic!("the failed check is not observed: {other:?}"),
        };
        assert!(error.contains("sweep.json"), "{error}");
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn the_health_record_marks_a_sweep_that_has_passed_its_deadline() {
        let dir = crate::file::scratch("overdue");
        let mut runner = runner(&dir);
        let overdue = |runner: &mut Runner| {
            runner.write_health();
            let bytes = crate::file::read(&crate::health::path(&dir), crate::health::BOUND)
                .expect("the record reads")
                .expect("the record exists");
            let health: crate::health::Health =
                serde_json::from_slice(&bytes).expect("the record parses");
            health.sweep_overdue
        };
        assert_eq!(overdue(&mut runner), Some(false));
        runner.sweep_due = Some(Instant::now());
        assert_eq!(overdue(&mut runner), Some(true));
        runner.sweep_due = Instant::now().checked_add(Duration::from_secs(3_600));
        assert_eq!(overdue(&mut runner), Some(false));
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// Each state the runner checks when it applies a pass's candidate,
    /// set one at a time on a root that is otherwise retirable.
    #[derive(Clone, Copy, Debug)]
    enum Forbidden {
        Nothing,
        Current,
        ConfirmedSince,
        AssignedBuild,
        Confirming,
        Pending,
        Locked,
        LineAfterStamp,
        CursorAfterStamp,
        CursorReplacedAtItsTime,
        SweepAfterStamp,
        FindingAfterStamp,
        StateLocked,
    }

    /// Applies one finished pass that names the root of nonce `00` deletable
    /// with the stamp taken before `forbidden` is set, and reports whether
    /// the root was marked deleting and whether its directory was removed.
    fn applied(forbidden: Forbidden) -> (bool, bool) {
        let dir = crate::file::scratch(&format!("apply-{forbidden:?}"));
        let mut runner = runner(&dir);
        let campaign = unconfirmed_root(&mut runner, "00");
        let root_dir = crate::state::roots(&dir).join(&campaign);
        std::fs::create_dir_all(root_dir.join("confirm")).expect("the confirm directory");
        std::fs::write(root_dir.join("confirm/confirmed"), "1").expect("the cursor");
        let finding = root_dir.join("confirm/state/findings/f1");
        std::fs::create_dir_all(&finding).expect("a finding directory");
        std::fs::write(root_dir.join("sweep.json"), "{}").expect("the sweep state");
        crate::file::private_dir(&crate::snapshot::uploads(&dir)).expect("the uploads directory");
        let document = Document {
            format: 1,
            name: "sim".into(),
            profiles: vec!["a".into()],
            counts: BTreeMap::new(),
            batch: 30,
            wall: 600,
            memory: 1 << 30,
            processes: 64,
            stint: 600,
        };
        let assigned = |build: String| Commit {
            format: 1,
            commit: "b".repeat(40),
            build,
            campaign: crate::file::sha256(b"d"),
        };
        runner.latest = Some((document.clone(), assigned(crate::file::sha256(b"other"))));
        let stamp = crate::snapshot::stamp(&root_dir);
        // A later write of the same length and contents is told apart by
        // its modification time.
        std::thread::sleep(Duration::from_millis(20));
        let mut holder = None;
        let root = runner.state.roots.get_mut(&campaign).expect("the root");
        match forbidden {
            Forbidden::Nothing => {}
            Forbidden::Current => runner.state.current = Some(campaign.clone()),
            Forbidden::ConfirmedSince => {
                runner.confirmed_since.insert(campaign.clone());
            }
            Forbidden::AssignedBuild => {
                runner.latest = Some((document, assigned(root.build.clone())));
            }
            Forbidden::Confirming => root.confirmation = Confirmation::Held("held".into()),
            Forbidden::Pending => root.pending = true,
            Forbidden::Locked => {
                holder = crate::file::lock_dir(&root_dir).expect("the lock is free");
            }
            Forbidden::LineAfterStamp => {
                let mut list = std::fs::OpenOptions::new()
                    .append(true)
                    .open(root_dir.join("suspects.jsonl"))
                    .expect("the suspect list");
                std::io::Write::write_all(&mut list, b"{}\n").expect("a late line");
            }
            Forbidden::CursorAfterStamp => {
                std::fs::write(root_dir.join("confirm/confirmed"), "1").expect("the cursor");
            }
            Forbidden::CursorReplacedAtItsTime => {
                let cursor = root_dir.join("confirm/confirmed");
                let modified = std::fs::metadata(&cursor)
                    .and_then(|meta| meta.modified())
                    .expect("the cursor's time");
                let staged = root_dir.join("confirm/.confirmed");
                std::fs::write(&staged, "1").expect("a same-length cursor");
                std::fs::File::options()
                    .write(true)
                    .open(&staged)
                    .and_then(|file| file.set_modified(modified))
                    .expect("the cursor's time kept");
                std::fs::rename(&staged, &cursor).expect("the cursor replaced");
            }
            Forbidden::SweepAfterStamp => {
                std::fs::write(root_dir.join("sweep.json"), "{}").expect("the sweep state");
            }
            Forbidden::FindingAfterStamp => {
                std::fs::write(finding.join("disposition"), "{}").expect("a disposition");
            }
            Forbidden::StateLocked => {
                holder = crate::file::lock_dir(&root_dir.join("confirm/state"))
                    .expect("the lock is free");
            }
        }
        let output = crate::pass::Output {
            errors: Vec::new(),
            deletable: vec![(campaign.clone(), stamp)],
        };
        runner.pass = Some(passing(std::thread::spawn(move || output), &[]));
        while !runner
            .pass
            .as_ref()
            .is_some_and(|pass| pass.handle.is_finished())
        {
            std::thread::sleep(Duration::from_millis(1));
        }
        runner.poll_pass().expect("the result is applied");
        assert!(runner.pass.is_none(), "the finished pass was applied");
        drop(holder);
        let marked = runner
            .state
            .roots
            .get(&campaign)
            .is_none_or(|root| root.deleting);
        if !marked {
            assert!(
                root_dir.join("suspects.jsonl").exists(),
                "the root stays whole"
            );
        }
        let removed = !root_dir.exists();
        std::fs::remove_dir_all(&dir).expect("cleanup");
        (marked, removed)
    }

    #[test]
    fn a_build_is_adopted_only_after_its_fetch_returns() {
        let dir = crate::file::scratch("adopt-after-fetch");
        let mut runner = runner(&dir);
        crate::file::private_dir(&crate::state::assignments(&dir)).expect("the copies");
        let campaign = unconfirmed_root(&mut runner, "00");
        let build = runner.state.roots[&campaign].build.clone();
        runner.state.roots.clear();
        let commit = Commit {
            format: 1,
            commit: "a".repeat(40),
            build,
            campaign: crate::file::sha256(b"c"),
        };
        assert!(runner.on_disk(&commit), "the tree is at its final path");
        let document = Document {
            format: 1,
            name: "sim".into(),
            profiles: vec!["a".into()],
            counts: BTreeMap::new(),
            batch: 30,
            wall: 600,
            memory: 1 << 30,
            processes: 64,
            stint: 600,
        };
        runner.latest = Some((document.clone(), commit.clone()));
        admit(&mut runner, &document, &commit);
        let (release, released) = std::sync::mpsc::channel::<()>();
        runner.fetch = Some(super::Fetching {
            commit: commit.clone(),
            handle: std::thread::spawn(move || {
                let _ = released.recv();
                Ok(())
            }),
        });
        runner.compose().expect("the stint composes");
        assert!(runner.assignment.is_none(), "a running fetch's build waits");
        runner.fetched = Some(commit.clone());
        runner.compose().expect("the stint composes");
        assert!(
            runner.assignment.is_none(),
            "a running fetch's build waits in the fetched arm too"
        );
        release.send(()).expect("the fetch returns");
        while !runner
            .fetch
            .as_ref()
            .is_some_and(|fetch| fetch.handle.is_finished())
        {
            std::thread::sleep(Duration::from_millis(1));
        }
        runner.poll_fetch().expect("the fetch is joined");
        runner.compose().expect("the stint composes");
        assert!(
            runner.assignment.is_none(),
            "the returned fetch's build waits for its probe"
        );
        admit(&mut runner, &document, &commit);
        runner.compose().expect("the stint composes");
        assert_eq!(
            runner
                .assignment
                .as_ref()
                .map(|assignment| &assignment.commit),
            Some(&commit),
            "a returned fetch's build is adopted"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// A build on disk and the commit record that names it.
    fn installed(runner: &mut Runner) -> Commit {
        let campaign = unconfirmed_root(runner, "00");
        let build = runner.state.roots[&campaign].build.clone();
        runner.state.roots.clear();
        Commit {
            format: 1,
            commit: "a".repeat(40),
            build,
            campaign: crate::file::sha256(b"c"),
        }
    }

    fn admit(runner: &mut Runner, document: &Document, commit: &Commit) {
        let pair = Pair::new(&commit.build, &document.profiles);
        runner.probed.insert(pair, Verdict::Admitted);
    }

    fn asked(runner: &mut Runner) -> Option<Pair> {
        runner.start_probe();
        let probing = runner.probe.take()?;
        let _ = probing.handle.join();
        Some(probing.pair)
    }

    fn build_on_disk(state: &Path, content: &str) -> Commit {
        let build = crate::file::sha256(content.as_bytes());
        let archive = build::archive(state, &build);
        crate::file::private_dir(&archive).expect("the archive directory");
        crate::file::replace(&archive.join("build"), content.as_bytes()).expect("the build record");
        crate::file::binary(&build::campaign(state, &build), b"c");
        let commit = Commit {
            format: 1,
            commit: "a".repeat(40),
            build: build.clone(),
            campaign: crate::file::sha256(b"c"),
        };
        let record = serde_json::to_vec(&commit).expect("the commit record");
        crate::file::replace(&build::record(state, &build), &record).expect("the commit record");
        commit
    }

    fn in_force(runner: &Runner) -> Option<&Commit> {
        runner
            .assignment
            .as_ref()
            .map(|assignment| &assignment.commit)
    }

    #[test]
    fn a_fetched_build_stays_the_candidate_while_its_copy_waits_for_a_verdict() {
        let dir = crate::file::scratch("fetched-kept");
        let mut runner = runner(&dir);
        crate::file::private_dir(&crate::state::assignments(&dir)).expect("the copies");
        let first = installed(&mut runner);
        let second = build_on_disk(&dir, "second");
        let read = document(vec!["a".into()]);
        admit(&mut runner, &read, &first);
        runner.latest = Some((read.clone(), first.clone()));
        runner.compose().expect("the stint composes");
        assert_eq!(in_force(&runner), Some(&first));

        runner.fetched = Some(second.clone());
        runner.latest = Some((read.clone(), second.clone()));
        runner.compose().expect("the stint composes");
        assert_eq!(in_force(&runner), Some(&first), "the verdict is pending");

        admit(&mut runner, &read, &second);
        let absent = Commit {
            build: crate::file::sha256(b"absent"),
            ..second.clone()
        };
        runner.latest = Some((read.clone(), absent));
        runner.compose().expect("the stint composes");
        assert_eq!(
            in_force(&runner),
            Some(&second),
            "the admitted fetched build is adopted behind a moved source"
        );

        runner.latest = Some((read, second.clone()));
        runner.compose().expect("the stint composes");
        assert_eq!(
            runner.fetched, None,
            "a copy of the latest build took force"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn the_kept_verdicts_are_those_of_the_wanted_pair_and_of_the_pair_in_force() {
        let dir = crate::file::scratch("kept-verdicts");
        let mut runner = runner(&dir);
        crate::file::private_dir(&crate::state::assignments(&dir)).expect("the copies");
        let commit = installed(&mut runner);
        let first = document(vec!["a".into()]);
        let serving = Pair::new(&commit.build, &first.profiles);
        admit(&mut runner, &first, &commit);
        runner.latest = Some((first, commit.clone()));
        runner.compose().expect("the stint composes");
        for name in ["b", "c", "d"] {
            let next = document(vec![name.into()]);
            let wanted = Pair::new(&commit.build, &next.profiles);
            runner
                .probed
                .insert(wanted.clone(), Verdict::Refused("refused".to_owned()));
            runner.latest = Some((next, commit.clone()));
            runner.compose().expect("the stint composes");
            let kept: Vec<&Pair> = runner.probed.keys().collect();
            assert_eq!(kept.len(), 2, "{name}: {kept:?}");
            assert!(
                kept.contains(&&serving) && kept.contains(&&wanted),
                "{name}"
            );
        }
        let second = document(vec!["e".into()]);
        admit(&mut runner, &second, &commit);
        runner.latest = Some((second.clone(), commit.clone()));
        runner.compose().expect("the stint composes");
        let left = runner.probed.contains_key(&serving);
        runner.latest = Some((document(vec!["a".into()]), commit.clone()));
        runner.compose().expect("the stint composes");
        let in_force = runner.assignment.as_ref().expect("a copy in force");
        assert_eq!(
            (left, &in_force.document.profiles),
            (false, &second.profiles),
            "a pair that left force and is named again waits for a new verdict"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_refused_fetched_build_the_documents_left_is_released() {
        for readable in [true, false] {
            let dir = crate::file::scratch(&format!("refused-fetched-{readable}"));
            let mut runner = runner(&dir);
            crate::file::private_dir(&crate::state::assignments(&dir)).expect("the copies");
            let serving = installed(&mut runner);
            let read = document(vec!["a".into()]);
            admit(&mut runner, &read, &serving);
            runner.latest = Some((read.clone(), serving.clone()));
            runner.compose().expect("the stint composes");
            let fetched = build_on_disk(&dir, "second");
            runner.fetched = Some(fetched.clone());
            runner.probed.insert(
                Pair::new(&fetched.build, &read.profiles),
                Verdict::Refused("refused".to_owned()),
            );
            if !readable {
                std::fs::remove_file(build::record(&dir, &fetched.build))
                    .expect("the fetched build's record leaves");
            }
            let absent = Commit {
                build: crate::file::sha256(b"absent"),
                ..serving.clone()
            };
            runner.latest = Some((read, absent));
            runner.compose().expect("the stint composes");
            assert_eq!(
                (runner.fetched.as_ref(), in_force(&runner)),
                (None, Some(&serving)),
                "record readable {readable}: the refused build is forgotten, whichever build \
                 the stint selects, and the copy in force stays"
            );
            let named = format!(
                "the profile probe of builds/{} refused the copy: refused",
                fetched.build
            );
            assert_eq!(
                runner.copy_error,
                Some(named),
                "record readable {readable}: the stint of the release names the refusal"
            );
            assert!(
                build::dir(&dir, &fetched.build).exists(),
                "record readable {readable}: the tree stands until the store pass"
            );
            runner.finish_deletions().expect("the pass ends");
            assert!(
                !build::dir(&dir, &fetched.build).exists(),
                "record readable {readable}: the refused build's tree is removed"
            );
            assert!(
                build::dir(&dir, &serving.build).exists(),
                "record readable {readable}: the build in force stays"
            );
            runner.compose().expect("the stint composes");
            assert_eq!(
                runner.copy_error, None,
                "record readable {readable}: the next stint accepts the copy of the build in \
                 force and ends the refusal"
            );
            std::fs::remove_dir_all(&dir).expect("cleanup");
        }
    }

    fn with_a_fetched_fallback(dir: &Path) -> (Runner, Commit, Commit) {
        let mut runner = runner(dir);
        crate::file::private_dir(&crate::state::assignments(dir)).expect("the copies");
        let serving = installed(&mut runner);
        let read = document(vec!["a".into()]);
        admit(&mut runner, &read, &serving);
        runner.latest = Some((read.clone(), serving.clone()));
        runner.compose().expect("the stint composes");
        let fetched = build_on_disk(dir, "second");
        runner.fetched = Some(fetched.clone());
        let absent = Commit {
            build: crate::file::sha256(b"absent"),
            ..serving.clone()
        };
        runner.latest = Some((read, absent));
        (runner, serving, fetched)
    }

    #[test]
    fn a_refusal_that_returns_after_the_fetched_builds_record_stopped_reading_releases_it() {
        let dir = crate::file::scratch("refusal-behind-record");
        let (mut runner, serving, fetched) = with_a_fetched_fallback(&dir);
        let pair = Pair::new(&fetched.build, &["a".to_owned()]);
        assert_eq!(runner.wanted(), Some(pair.clone()));
        std::fs::remove_file(build::record(&dir, &fetched.build))
            .expect("the fetched build's record leaves");
        let returns = |runner: &mut Runner, judged: Result<Verdict, String>| {
            runner.probe = Some(Probing {
                pair: pair.clone(),
                handle: finished(judged),
                stale: false,
            });
            runner.poll_probe().expect("the probe is joined");
            runner.compose().expect("the stint composes");
        };
        returns(&mut runner, Ok(Verdict::Refused("refused".to_owned())));
        assert_eq!(
            (runner.fetched.as_ref(), in_force(&runner)),
            (None, Some(&serving)),
            "the refusal of a fetched build whose record stopped reading is dropped"
        );
        assert_eq!(
            runner.copy_error,
            Some(format!(
                "the profile probe of builds/{} refused the copy: refused",
                fetched.build
            ))
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_fetched_build_that_fails_its_check_with_no_refusal_held_is_released_and_its_tree_goes() {
        for pruned in [false, true] {
            let dir = crate::file::scratch(&format!("released-unrefused-{pruned}"));
            let (mut runner, serving, fetched) = with_a_fetched_fallback(&dir);
            if pruned {
                runner.probed.insert(
                    Pair::new(&fetched.build, &["a".to_owned()]),
                    Verdict::Refused("refused".to_owned()),
                );
                let named = runner.latest.take().expect("the latest read").1;
                runner.latest = Some((document(vec!["b".into()]), named));
                runner.compose().expect("the stint composes");
                assert_eq!(
                    (runner.fetched.as_ref(), runner.probed.len()),
                    (Some(&fetched), 1),
                    "a build that reads is asked under the new set, which drops the refusal \
                     under the earlier one"
                );
            }
            std::fs::remove_file(build::record(&dir, &fetched.build))
                .expect("the fetched build's record leaves");
            runner.compose().expect("the stint composes");
            assert_eq!(
                (
                    runner.fetched.as_ref(),
                    runner.copy_error.as_deref(),
                    in_force(&runner)
                ),
                (None, None, Some(&serving)),
                "refusal dropped {pruned}: a build that no probe can ask stays the candidate"
            );
            runner.finish_deletions().expect("the cleanup runs");
            assert!(
                !build::dir(&dir, &fetched.build).exists(),
                "refusal dropped {pruned}: the released build keeps its tree"
            );
            assert!(build::dir(&dir, &serving.build).exists());
            std::fs::remove_dir_all(&dir).expect("cleanup");
        }
    }

    #[test]
    fn a_fetched_build_refused_under_an_earlier_profile_set_is_released_once_it_fails_its_check() {
        for readable in [true, false] {
            let dir = crate::file::scratch(&format!("refused-earlier-{readable}"));
            let (mut runner, serving, fetched) = with_a_fetched_fallback(&dir);
            runner.probed.insert(
                Pair::new(&fetched.build, &["a".to_owned()]),
                Verdict::Refused("refused".to_owned()),
            );
            if !readable {
                std::fs::remove_file(build::record(&dir, &fetched.build))
                    .expect("the fetched build's record leaves");
            }
            let named = runner.latest.take().expect("the latest read").1;
            runner.latest = Some((document(vec!["b".into()]), named));
            runner.compose().expect("the stint composes");
            let (kept, refusal) = if readable {
                (Some(&fetched), None)
            } else {
                let refusal = format!(
                    "the profile probe of builds/{} refused the copy: refused",
                    fetched.build
                );
                (None, Some(refusal))
            };
            assert_eq!(
                (runner.fetched.as_ref(), in_force(&runner)),
                (kept, Some(&serving)),
                "record readable {readable}: a build that reads is asked under the new set, \
                 and a build that fails its check leaves with its earlier refusal"
            );
            assert_eq!(runner.copy_error, refusal, "record readable {readable}");
            std::fs::remove_dir_all(&dir).expect("cleanup");
        }
    }

    #[test]
    fn a_returned_fetch_of_the_current_roots_build_drops_its_queued_observation() {
        let dir = crate::file::scratch("observed-behind-fetch");
        let mut runner = runner(&dir);
        let campaign = unconfirmed_root(&mut runner, "00");
        runner.state.current = Some(campaign.clone());
        let build = runner.state.roots[&campaign].build.clone();
        let returned = |runner: &mut Runner, build: String| {
            runner.observed = Some(Err("an observation by the binary before".to_owned()));
            runner.fetch = Some(super::Fetching {
                commit: Commit {
                    format: 1,
                    commit: "a".repeat(40),
                    build,
                    campaign: crate::file::sha256(b"c"),
                },
                handle: finished(Ok(())),
            });
            runner.poll_fetch().expect("the fetch is joined");
            runner.observed.is_some()
        };
        assert!(
            returned(&mut runner, crate::file::sha256(b"another build")),
            "a fetch of another build drops the current root's observation"
        );
        assert!(
            !returned(&mut runner, build),
            "an observation by the replaced binary is stored beside the new commit"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    fn settled_behind_a_fetch(
        name: &str,
        of_the_root: bool,
        returned: Result<(), String>,
    ) -> String {
        let dir = crate::file::scratch(name);
        let mut runner = runner(&dir);
        let campaign = unconfirmed_root(&mut runner, "00");
        runner.state.current = Some(campaign.clone());
        let root = runner.state.roots[&campaign].clone();
        let tree = crate::state::roots(&dir).join(&campaign);
        crate::file::private_dir(&tree.join("confirm")).expect("the confirm directory");
        std::fs::write(tree.join("sweep.json"), "{}").expect("the sweep state");
        crate::file::replace(&tree.join("confirm/confirmed"), b"5").expect("the cursor");
        let build = if of_the_root {
            root.build.clone()
        } else {
            crate::file::sha256(b"another build")
        };
        runner.observed = Some(Ok(crate::snapshot::Observation {
            root,
            sweep_status: serde_json::json!({}),
            list_length: 0,
            stamp: crate::snapshot::stamp(&tree),
        }));
        runner.fetch = Some(super::Fetching {
            commit: Commit {
                format: 1,
                commit: "a".repeat(40),
                build,
                campaign: crate::file::sha256(b"c"),
            },
            handle: finished(returned),
        });
        runner.settle();
        assert!(runner.fetch.is_none(), "the fetch is still held");
        assert_eq!(runner.bucket.calls(), 0, "the fixture reached the store");
        let errors = runner.upload_errors.join("; ");
        std::fs::remove_dir_all(&dir).expect("cleanup");
        errors
    }

    #[test]
    fn a_stop_observes_the_current_root_again_behind_a_fetch_that_replaced_its_build() {
        // The fixture's cursor counts five lines past the observed list, so a
        // snapshot from the queued observation names the count. A fresh
        // observation fails at `sweep-status`.
        let replaced = settled_behind_a_fetch("settle-replaced", true, Ok(()));
        assert!(
            replaced.contains("sweep-status") && !replaced.contains("confirm counts 5 lines"),
            "the stop stores the observation that the replaced binary made: {replaced}"
        );
        let other = settled_behind_a_fetch("settle-other", false, Ok(()));
        assert!(
            other.contains("confirm counts 5 lines"),
            "a fetch of another build drops the current root's observation: {other}"
        );
        let failed = settled_behind_a_fetch("settle-failed", true, Err("no download".to_owned()));
        assert!(
            failed.contains("confirm counts 5 lines"),
            "a failed fetch drops the observation of the tree it left in place: {failed}"
        );
    }

    #[test]
    fn a_fetched_build_refused_under_an_earlier_profile_set_stays_while_a_fetch_of_its_id_runs() {
        let dir = crate::file::scratch("refused-earlier-fetching");
        let (mut runner, _, fetched) = with_a_fetched_fallback(&dir);
        runner.probed.insert(
            Pair::new(&fetched.build, &["a".to_owned()]),
            Verdict::Refused("refused".to_owned()),
        );
        let named = runner.latest.take().expect("the latest read").1;
        runner.latest = Some((document(vec!["b".into()]), named));
        let (release, released) = std::sync::mpsc::channel::<()>();
        runner.fetch = Some(super::Fetching {
            commit: Commit {
                campaign: crate::file::sha256(b"another binary"),
                ..fetched.clone()
            },
            handle: std::thread::spawn(move || {
                let _ = released.recv();
                Ok(())
            }),
        });
        std::fs::remove_file(build::record(&dir, &fetched.build))
            .expect("the record leaves, as under a fetch that replaces the tree");
        runner.compose().expect("the stint composes");
        let kept = runner.fetched.clone();
        release.send(()).expect("the fetch returns");
        let fetching = runner.fetch.take().expect("the fetch");
        let _ = fetching.handle.join();
        assert_eq!(
            kept,
            Some(fetched),
            "a running fetch of the build's id reads as a failed check of its tree"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_releasing_stint_that_selects_the_named_build_judges_that_builds_pair() {
        for refused in [false, true] {
            let dir = crate::file::scratch(&format!("release-named-{refused}"));
            let (mut runner, serving, fetched) = with_a_fetched_fallback(&dir);
            let read = document(vec!["a".into()]);
            runner.probed.insert(
                Pair::new(&fetched.build, &read.profiles),
                Verdict::Refused("refused".to_owned()),
            );
            let named = build_on_disk(&dir, "third");
            runner.latest = Some((read.clone(), named.clone()));
            let verdict = if refused {
                Verdict::Refused("no bounds".to_owned())
            } else {
                Verdict::Admitted
            };
            runner
                .probed
                .insert(Pair::new(&named.build, &read.profiles), verdict);
            runner.compose().expect("the stint composes");
            let (force, error) = if refused {
                let refusal = format!(
                    "the profile probe of builds/{} refused the copy: no bounds",
                    named.build
                );
                (&serving, Some(refusal))
            } else {
                (&named, None)
            };
            assert_eq!(
                (runner.fetched.as_ref(), in_force(&runner)),
                (None, Some(force)),
                "named build refused {refused}: the refused fetched build is forgotten, and \
                 the stint judges the pair of the build current.json names"
            );
            assert_eq!(
                runner.copy_error, error,
                "named build refused {refused}: the stint names the released build's refusal \
                 where it judged the named build's pair"
            );
            std::fs::remove_dir_all(&dir).expect("cleanup");
        }
    }

    #[test]
    fn a_stint_beside_the_fetch_of_the_fetched_builds_id_selects_the_build_in_force() {
        let dir = crate::file::scratch("same-id-compose");
        let (mut runner, serving, fetched) = with_a_fetched_fallback(&dir);
        let named = Commit {
            campaign: crate::file::sha256(b"another binary"),
            ..fetched.clone()
        };
        let read = document(vec!["b".into()]);
        runner.latest = Some((read.clone(), named.clone()));
        admit(&mut runner, &read, &serving);
        assert_eq!(
            runner.wanted(),
            Some(Pair::new(&fetched.build, &read.profiles)),
            "with no fetch of its id, the installed binary stays the runner's choice"
        );
        let (release, released) = std::sync::mpsc::channel::<()>();
        runner.fetch = Some(super::Fetching {
            commit: named,
            handle: std::thread::spawn(move || {
                let _ = released.recv();
                Ok(())
            }),
        });
        runner.compose().expect("the stint composes");
        let copy = runner.assignment.clone().expect("a copy in force");
        release.send(()).expect("the fetch returns");
        let fetching = runner.fetch.take().expect("the fetch");
        let _ = fetching.handle.join();
        assert_eq!(
            (&copy.commit, &copy.document.profiles),
            (&serving, &read.profiles),
            "while the fetch of that id runs, the stint selects the build in force and \
             judges its pair"
        );
        assert_eq!(
            runner.fetched.as_ref(),
            Some(&fetched),
            "current.json names the fetched build's id, so it stays the candidate"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn the_stint_that_releases_a_refused_build_accepts_no_copy_of_a_changed_document() {
        let dir = crate::file::scratch("release-changed");
        let mut runner = runner(&dir);
        crate::file::private_dir(&crate::state::assignments(&dir)).expect("the copies");
        let serving = installed(&mut runner);
        let first = document(vec!["a".into()]);
        admit(&mut runner, &first, &serving);
        runner.latest = Some((first, serving.clone()));
        runner.compose().expect("the stint composes");
        let (copy, digest) = (runner.assignment.clone(), runner.state.assignment.clone());
        assert!(copy.is_some() && digest.is_some(), "a copy is in force");
        let fetched = build_on_disk(&dir, "second");
        runner.fetched = Some(fetched.clone());
        let changed = document(vec!["b".into()]);
        runner.probed.insert(
            Pair::new(&fetched.build, &changed.profiles),
            Verdict::Refused("refused".to_owned()),
        );
        admit(&mut runner, &changed, &serving);
        let absent = Commit {
            build: crate::file::sha256(b"absent"),
            ..serving.clone()
        };
        runner.latest = Some((changed.clone(), absent));
        runner.compose().expect("the stint composes");
        let named = format!(
            "the profile probe of builds/{} refused the copy: refused",
            fetched.build
        );
        assert_eq!(
            (runner.fetched.as_ref(), runner.copy_error.as_ref()),
            (None, Some(&named)),
            "the stint releases the refused build and names its refusal"
        );
        assert_eq!(
            (&runner.assignment, &runner.state.assignment),
            (&copy, &digest),
            "the releasing stint keeps the copy in force with every field, under its recorded \
             digest, though the changed document's pair with the build in force is admitted"
        );
        let stored = crate::state::stored(&dir).expect("state.json reads");
        assert_eq!(
            stored.map(|state| state.assignment),
            Some(digest),
            "state.json names the copy that was in force before the release"
        );
        runner.compose().expect("the stint composes");
        assert_eq!(
            (
                runner.assignment.as_ref().map(|copy| &copy.document),
                runner.copy_error.as_ref()
            ),
            (Some(&changed), None),
            "the stint behind the release accepts the copy of the changed document"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_refused_fetched_build_that_is_in_force_keeps_its_tree() {
        let dir = crate::file::scratch("refused-in-force");
        let mut runner = runner(&dir);
        crate::file::private_dir(&crate::state::assignments(&dir)).expect("the copies");
        let fetched = installed(&mut runner);
        let first = document(vec!["a".into()]);
        let absent = Commit {
            build: crate::file::sha256(b"absent"),
            ..fetched.clone()
        };
        admit(&mut runner, &first, &fetched);
        runner.fetched = Some(fetched.clone());
        runner.latest = Some((first.clone(), absent.clone()));
        runner.compose().expect("the stint composes");
        assert_eq!(
            (runner.fetched.as_ref(), in_force(&runner)),
            (Some(&fetched), Some(&fetched)),
            "the fetched build takes force behind a source that names an absent build"
        );
        let second = document(vec!["b".into()]);
        runner.probed.insert(
            Pair::new(&fetched.build, &second.profiles),
            Verdict::Refused("refused".to_owned()),
        );
        runner.latest = Some((second, absent));
        runner.compose().expect("the stint composes");
        let named = format!(
            "the profile probe of builds/{} refused the copy: refused",
            fetched.build
        );
        assert_eq!(
            runner.copy_error.as_ref(),
            Some(&named),
            "the stint of the release names the refusal"
        );
        runner.finish_deletions().expect("the pass ends");
        assert_eq!(
            runner.fetched, None,
            "the refused pair's build is forgotten"
        );
        assert_eq!(
            runner.assignment.as_ref().map(|copy| &copy.document),
            Some(&first),
            "the first copy stays in force"
        );
        assert!(
            build::dir(&dir, &fetched.build).exists(),
            "the pass keeps the tree of the build in force"
        );
        runner.compose().expect("the stint composes");
        assert_eq!(
            runner.copy_error,
            Some(named),
            "the next stint judges the same pair with the build in force and keeps the \
             refusal named"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_stint_with_no_usable_build_keeps_the_verdict_of_the_pair_in_force_alone() {
        let dir = crate::file::scratch("prune-unusable");
        let mut runner = runner(&dir);
        crate::file::private_dir(&crate::state::assignments(&dir)).expect("the copies");
        let serving = installed(&mut runner);
        let read = document(vec!["a".into()]);
        admit(&mut runner, &read, &serving);
        runner.latest = Some((read.clone(), serving.clone()));
        runner.compose().expect("the stint composes");
        let fetched = build_on_disk(&dir, "second");
        runner.fetched = Some(fetched.clone());
        runner.probed.insert(
            Pair::new(&fetched.build, &read.profiles),
            Verdict::Refused("refused".to_owned()),
        );
        let absent = Commit {
            build: crate::file::sha256(b"absent"),
            ..serving.clone()
        };
        runner.latest = Some((read.clone(), absent));
        std::fs::remove_dir_all(build::dir(&dir, &serving.build)).expect("the build leaves");
        for stint in 0..2 {
            runner.compose().expect("the stint composes");
            assert_eq!(runner.fetched, None, "stint {stint}: the refused build");
        }
        let kept: Vec<&Pair> = runner.probed.keys().collect();
        assert_eq!(
            kept,
            [&Pair::new(&serving.build, &read.profiles)],
            "the released build's refusal is dropped with no build to select"
        );
        assert_eq!(in_force(&runner), Some(&serving), "the copy in force stays");
        let named = format!(
            "the profile probe of builds/{} refused the copy: refused",
            fetched.build
        );
        assert_eq!(runner.copy_error, Some(named));
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_refused_fetched_build_stays_while_the_latest_commit_names_its_build_id() {
        let dir = crate::file::scratch("refused-same-id");
        let mut runner = runner(&dir);
        crate::file::private_dir(&crate::state::assignments(&dir)).expect("the copies");
        let serving = installed(&mut runner);
        let read = document(vec!["a".into()]);
        admit(&mut runner, &read, &serving);
        runner.latest = Some((read.clone(), serving.clone()));
        runner.compose().expect("the stint composes");
        let fetched = build_on_disk(&dir, "second");
        runner.fetched = Some(fetched.clone());
        let pair = Pair::new(&fetched.build, &read.profiles);
        runner
            .probed
            .insert(pair.clone(), Verdict::Refused("refused".to_owned()));
        let rebuilt = Commit {
            campaign: crate::file::sha256(b"another binary"),
            ..fetched.clone()
        };
        runner.latest = Some((read, rebuilt));
        runner.compose().expect("the stint composes");
        assert_eq!(
            (runner.fetched.as_ref(), in_force(&runner)),
            (Some(&fetched), Some(&serving)),
            "the installed binary stays the candidate and the copy in force stays"
        );
        assert!(runner.probed.contains_key(&pair), "its refusal is kept");
        let named = format!(
            "the profile probe of builds/{} refused the copy: refused",
            fetched.build
        );
        assert_eq!(runner.copy_error, Some(named));
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_fetched_build_is_forgotten_once_the_latest_read_names_another_usable_build() {
        let dir = crate::file::scratch("fetched-left");
        let mut runner = runner(&dir);
        crate::file::private_dir(&crate::state::assignments(&dir)).expect("the copies");
        let serving = installed(&mut runner);
        let read = document(vec!["a".into()]);
        admit(&mut runner, &read, &serving);
        runner.latest = Some((read.clone(), serving.clone()));
        runner.compose().expect("the stint composes");
        let fetched = build_on_disk(&dir, "second");
        runner.fetched = Some(fetched.clone());
        let named = build_on_disk(&dir, "third");
        runner.probed.insert(
            Pair::new(&named.build, &read.profiles),
            Verdict::Refused("refused".to_owned()),
        );
        runner.latest = Some((read, named.clone()));
        runner.compose().expect("the stint composes");
        assert_eq!(
            (runner.fetched.as_ref(), in_force(&runner)),
            (None, Some(&serving)),
            "the stint selects the named build, so the fetched one is forgotten"
        );
        runner.finish_deletions().expect("the pass ends");
        let on_disk = |commit: &Commit| build::dir(&dir, &commit.build).exists();
        assert_eq!(
            (on_disk(&fetched), on_disk(&named), on_disk(&serving)),
            (false, true, true),
            "the pass removes the forgotten build and keeps the named one and the one in force"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_build_that_nothing_else_keeps_stays_until_its_probe_has_ended() {
        let dir = crate::file::scratch("probe-holds-tree");
        let mut runner = runner(&dir);
        let serving = installed(&mut runner);
        let read = document(vec!["a".into()]);
        runner.latest = Some((read.clone(), serving));
        let released = build_on_disk(&dir, "second");
        let (release, waiting) = std::sync::mpsc::channel::<()>();
        runner.probe = Some(Probing {
            pair: Pair::new(&released.build, &read.profiles),
            handle: std::thread::spawn(move || {
                let _ = waiting.recv();
                Ok(Verdict::Admitted)
            }),
            stale: false,
        });
        runner.finish_deletions().expect("the pass ends");
        let stood = build::dir(&dir, &released.build).exists();
        release.send(()).expect("the probe returns");
        while !runner
            .probe
            .as_ref()
            .is_some_and(|probing| probing.handle.is_finished())
        {
            std::thread::sleep(Duration::from_millis(1));
        }
        runner.poll_probe().expect("the probe is joined");
        assert!(stood, "the tree stays while the probe's child may read it");
        runner.finish_deletions().expect("the pass ends");
        assert!(
            !build::dir(&dir, &released.build).exists(),
            "the pass behind the probe's end removes the tree"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_build_named_by_the_read_a_poll_takes_survives_the_pass_that_poll_ends() {
        let dir = crate::file::scratch("read-before-pass");
        let mut runner = runner(&dir);
        let serving = installed(&mut runner);
        let read = document(vec!["a".into()]);
        runner.latest = Some((read.clone(), serving));
        let named = build_on_disk(&dir, "second");
        admit(&mut runner, &read, &named);
        runner.record_started = Some((Instant::now(), runner.stint_seconds()));
        runner.pass = Some(passing(finished(crate::pass::Output::default()), &[]));
        runner.docs = Some(finished(Ok((read, named.clone()))));
        runner.tick().expect("the poll");
        assert!(
            runner.pass.is_none() && runner.docs.is_none() && runner.record.is_none(),
            "the poll took the pass and the read and started no upload"
        );
        assert!(
            build::dir(&dir, &named.build).exists(),
            "the pass keeps the build the read names"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_pair_the_documents_leave_and_name_again_between_two_stints_keeps_its_verdict() {
        let dir = crate::file::scratch("left-and-returned");
        let mut runner = runner(&dir);
        crate::file::private_dir(&crate::state::assignments(&dir)).expect("the copies");
        let commit = installed(&mut runner);
        let first = document(vec!["a".into()]);
        admit(&mut runner, &first, &commit);
        runner.latest = Some((first.clone(), commit.clone()));
        runner.compose().expect("the stint composes");
        let returning = document(vec!["b".into()]);
        let refused = Pair::new(&commit.build, &returning.profiles);
        runner
            .probed
            .insert(refused.clone(), Verdict::Refused("refused".to_owned()));
        runner.latest = Some((returning.clone(), commit.clone()));
        runner.compose().expect("the stint composes");

        let between = document(vec!["c".into()]);
        runner.docs = Some(finished(Ok((between.clone(), commit.clone()))));
        runner.poll_docs().expect("the read is taken");
        admit(&mut runner, &between, &commit);
        runner.docs = Some(finished(Ok((returning, commit.clone()))));
        runner.poll_docs().expect("the read is taken");
        assert_eq!(
            asked(&mut runner),
            None,
            "the returned pair has its verdict"
        );
        runner.compose().expect("the stint composes");
        let kept: Vec<&Pair> = runner.probed.keys().collect();
        assert_eq!(
            kept,
            [&Pair::new(&commit.build, &first.profiles), &refused],
            "the stint keeps the pair in force and the returned pair, and drops the one between"
        );
        assert_eq!(in_force(&runner), Some(&commit));
        assert_eq!(
            runner.assignment.as_ref().map(|copy| &copy.document),
            Some(&first),
            "the refused pair leaves the first copy in force"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn no_probe_starts_on_a_build_whose_fetch_is_running() {
        let dir = crate::file::scratch("probe-behind-fetch");
        let mut runner = runner(&dir);
        crate::file::private_dir(&crate::state::assignments(&dir)).expect("the copies");
        let commit = installed(&mut runner);
        let first = document(vec!["a".into()]);
        admit(&mut runner, &first, &commit);
        runner.latest = Some((first, commit.clone()));
        runner.compose().expect("the stint composes");
        assert_eq!(in_force(&runner), Some(&commit));

        let (release, released) = std::sync::mpsc::channel::<()>();
        runner.fetch = Some(super::Fetching {
            commit: commit.clone(),
            handle: std::thread::spawn(move || {
                let _ = released.recv();
                Ok(())
            }),
        });
        runner.latest = Some((document(vec!["b".into()]), commit.clone()));
        let started = asked(&mut runner);
        release.send(()).expect("the fetch returns");
        assert_eq!(started, None, "a probe started on the build being fetched");
        assert!(runner.probe_after.is_none(), "no retry wait is set");
        assert_eq!(runner.copy_error, None);
        while !runner
            .fetch
            .as_ref()
            .is_some_and(|fetch| fetch.handle.is_finished())
        {
            std::thread::sleep(Duration::from_millis(1));
        }
        runner.poll_fetch().expect("the fetch is joined");
        assert_eq!(
            asked(&mut runner),
            Some(Pair::new(&commit.build, &["b".to_owned()])),
            "the returned fetch's build is probed"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// The matching build and differing campaign make the fetch a
    /// replacement for the installed tree.
    fn named_under_another_binary(runner: &mut Runner) -> String {
        let campaign = unconfirmed_root(runner, "00");
        let named = Commit {
            format: 1,
            commit: "a".repeat(40),
            build: runner.state.roots[&campaign].build.clone(),
            campaign: crate::file::sha256(b"another binary"),
        };
        runner.latest = Some((document(vec!["a".into()]), named));
        runner.bucket = runner
            .bucket
            .halted_by(crate::capture::Halt::At(Instant::now()));
        campaign
    }

    fn fetch_starts(runner: &mut Runner) -> bool {
        runner.start_fetch();
        runner
            .fetch
            .take()
            .map(|fetching| fetching.handle.join())
            .is_some()
    }

    fn waits_for(runner: &Runner, reader: &str) -> bool {
        let noted = health_record(&runner.options.state)
            .fetch_error
            .unwrap_or_default();
        let build = &runner.latest.as_ref().expect("the latest read").1.build;
        noted
            == format!(
                "the fetch of builds/{build} waits for {reader} to end: \
                 builds/{build}/record.json names another campaign binary"
            )
    }

    #[test]
    fn a_fetch_that_replaces_a_tree_waits_for_the_sweep_of_the_copy_in_force() {
        let dir = crate::file::scratch("fetch-behind-sweep");
        let mut runner = runner(&dir);
        let campaign = named_under_another_binary(&mut runner);
        assign(&mut runner, 600);
        runner.sweep_due = Instant::now().checked_add(Duration::from_secs(3_600));
        assert!(
            !fetch_starts(&mut runner),
            "the fetch started while a sweep ran from the tree it replaces"
        );
        assert!(waits_for(&runner, "the sweep"), "the record names the wait");
        assert!(
            !runner.wants_confirm(&campaign),
            "a confirm starts on the tree while its fetch waits"
        );
        assert_eq!(
            asked(&mut runner),
            None,
            "a probe starts on the tree while its fetch waits"
        );
        let (input, builds, _) = runner.pass_input();
        assert!(
            !input.roots.contains_key(&campaign) && builds.is_empty(),
            "a store pass is given the tree while its fetch waits"
        );

        let installed = runner.assignment.as_ref().expect("the copy").commit.clone();
        let named = runner
            .latest
            .replace((document(vec!["a".into()]), installed));
        assert!(!fetch_starts(&mut runner), "the installed build is fetched");
        assert_eq!(
            health_record(&dir).fetch_error,
            None,
            "the record names a wait that has ended"
        );
        assert!(
            runner.wants_confirm(&campaign),
            "the wait outlived the read that names the installed binary"
        );

        runner.latest = named;
        runner.sweep_due = None;
        assert!(
            fetch_starts(&mut runner),
            "the fetch starts when the sweep has ended"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_fetch_that_replaces_a_tree_waits_for_the_confirm_of_a_root_of_its_build() {
        let dir = crate::file::scratch("fetch-behind-confirm");
        let mut runner = runner(&dir);
        let campaign = named_under_another_binary(&mut runner);
        let logs = super::logs(&dir);
        crate::file::private_dir(&logs).expect("the logs");
        let child = crate::child::spawn("confirm", Path::new("sleep"), &["60".to_owned()], &logs)
            .expect("a child starts");
        runner.confirm = Some(super::Confirming { child, campaign });
        assert!(
            !fetch_starts(&mut runner),
            "the fetch started while a confirm ran from the tree it replaces"
        );
        assert!(waits_for(&runner, "a confirm"), "the record names the wait");
        let mut confirming = runner.confirm.take().expect("the confirm");
        confirming.child.stop();
        assert!(
            fetch_starts(&mut runner),
            "the fetch starts when the confirm has ended"
        );
        assert_eq!(
            health_record(&dir).fetch_error,
            None,
            "the record names the wait of a fetch that has started"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_fetch_that_replaces_a_tree_waits_for_the_probe_of_its_build() {
        let dir = crate::file::scratch("fetch-behind-probe");
        let mut runner = runner(&dir);
        let campaign = named_under_another_binary(&mut runner);
        let build = runner.state.roots[&campaign].build.clone();
        let (release, released) = std::sync::mpsc::channel::<()>();
        runner.probe = Some(Probing {
            pair: Pair::new(&build, &["a".to_owned()]),
            handle: std::thread::spawn(move || {
                let _ = released.recv();
                Ok(Verdict::Admitted)
            }),
            stale: false,
        });
        assert!(
            !fetch_starts(&mut runner),
            "the fetch started while a probe ran from the tree it replaces"
        );
        assert!(
            waits_for(&runner, "the profile probe"),
            "the record names the wait"
        );
        release.send(()).expect("the probe returns");
        let probing = runner.probe.take().expect("the probe");
        let _ = probing.handle.join();
        assert!(
            fetch_starts(&mut runner),
            "the fetch starts when the probe has ended"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_fetch_that_replaces_a_tree_waits_for_a_store_pass_over_a_root_of_its_build() {
        let dir = crate::file::scratch("fetch-behind-pass");
        let mut runner = runner(&dir);
        let campaign = named_under_another_binary(&mut runner);
        let build = runner.state.roots[&campaign].build.clone();
        let other = crate::file::sha256(b"another build");
        let held = |builds: &[&str]| {
            let (release, released) = std::sync::mpsc::channel::<()>();
            let handle = std::thread::spawn(move || {
                let _ = released.recv();
                crate::pass::Output::default()
            });
            (release, passing(handle, builds))
        };
        let (release, pass) = held(&[&other]);
        runner.pass = Some(pass);
        assert!(
            fetch_starts(&mut runner),
            "a pass that was given no root of the build holds its fetch"
        );
        release.send(()).expect("the pass returns");
        let _ = runner.pass.take().expect("the pass").handle.join();
        let (release, pass) = held(&[&other, &build]);
        runner.pass = Some(pass);
        assert!(
            !fetch_starts(&mut runner),
            "the fetch started while a store pass ran from the tree it replaces"
        );
        assert!(
            waits_for(&runner, "the store pass"),
            "the record names the wait"
        );
        let root = runner.state.roots.remove(&campaign).expect("the root");
        assert!(
            !fetch_starts(&mut runner),
            "the fetch started under a pass that was given a root of the build, once the \
             root left the state"
        );
        runner.state.roots.insert(campaign, root);
        release.send(()).expect("the pass returns");
        let _ = runner.pass.take().expect("the pass").handle.join();
        assert!(
            fetch_starts(&mut runner),
            "the fetch starts when the pass has ended"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_store_pass_leaves_out_the_roots_of_a_build_that_waits_or_is_fetched_and_no_other() {
        for fetching in [false, true] {
            let dir = crate::file::scratch(&format!("pass-beside-fetch-{fetching}"));
            let mut runner = runner(&dir);
            let replaced = named_under_another_binary(&mut runner);
            let build = runner.state.roots[&replaced].build.clone();
            let other = crate::file::sha256(b"another build");
            let mut kept = runner.state.roots[&replaced].clone();
            kept.nonce = "1".repeat(32);
            kept.build = other.clone();
            let mut marked = kept.clone();
            marked.nonce = "2".repeat(32);
            marked.build = crate::file::sha256(b"a third build");
            marked.deleting = true;
            let kept_key = kept.campaign();
            for root in [kept, marked] {
                runner.state.roots.insert(root.campaign(), root);
            }
            runner.state.current = Some(replaced.clone());
            runner.observed = Some(Err("an observation of the current root".to_owned()));
            let (release, released) = std::sync::mpsc::channel::<()>();
            if fetching {
                let commit = runner.latest.clone().expect("the latest read").1;
                let handle = std::thread::spawn(move || {
                    let _ = released.recv();
                    Ok(())
                });
                runner.fetch = Some(super::Fetching { commit, handle });
            } else {
                runner.fetch_waits = Some((build.clone(), "the fetch waits".to_owned()));
            }
            let (input, builds, left) = runner.pass_input();
            let given: Vec<&String> = input.roots.keys().collect();
            assert_eq!(
                given.len(),
                2,
                "fetching {fetching}: the pass is given the two roots of the other builds"
            );
            assert!(
                !input.roots.contains_key(&replaced),
                "fetching {fetching}: the pass reads a tree that a fetch replaces"
            );
            assert_eq!(
                builds.iter().collect::<Vec<_>>(),
                [&other],
                "fetching {fetching}: the pass reads the tree of one build"
            );
            assert_eq!(left.iter().collect::<Vec<_>>(), [&replaced]);
            assert!(
                input.observed.is_none() && runner.observed.is_some(),
                "fetching {fetching}: the observation of a current root that was left out is \
                 taken"
            );
            runner.upload_errors = vec![
                format!("{replaced}: its snapshot failed"),
                format!("{kept_key}: its snapshot failed"),
            ];
            runner.record_uploads(&crate::pass::Output::default(), &left);
            assert_eq!(
                runner.upload_errors,
                [format!("{replaced}: its snapshot failed")],
                "fetching {fetching}: a pass clears the error of a root it left out, or keeps \
                 the error of one it read"
            );
            drop(release);
            if let Some(fetch) = runner.fetch.take() {
                let _ = fetch.handle.join();
            }
            runner.fetch_waits = None;
            let (input, builds, left) = runner.pass_input();
            assert_eq!(
                (input.roots.len(), builds.len(), left.len()),
                (3, 2, 0),
                "with no fetch due, the pass is given every root"
            );
            assert!(input.observed.is_some() && runner.observed.is_none());
            std::fs::remove_dir_all(&dir).expect("cleanup");
        }
    }

    #[test]
    fn a_pass_that_starts_beside_a_waiting_or_running_fetch_keeps_the_error_of_the_root_it_left_out()
     {
        for fetching in [false, true] {
            let dir = crate::file::scratch(&format!("pass-started-beside-fetch-{fetching}"));
            let mut runner = runner(&dir);
            let replaced = named_under_another_binary(&mut runner);
            let build = runner.state.roots[&replaced].build.clone();
            let other = crate::file::sha256(b"another build");
            let mut kept = runner.state.roots[&replaced].clone();
            kept.nonce = "1".repeat(32);
            kept.build = other.clone();
            let kept_key = kept.campaign();
            runner.state.roots.insert(kept_key.clone(), kept);
            let (release, released) = std::sync::mpsc::channel::<()>();
            if fetching {
                let commit = runner.latest.clone().expect("the latest read").1;
                let handle = std::thread::spawn(move || {
                    let _ = released.recv();
                    Ok(())
                });
                runner.fetch = Some(super::Fetching { commit, handle });
            } else {
                runner.fetch_waits = Some((build, "the fetch waits".to_owned()));
            }
            runner.upload_errors = vec![
                format!("{replaced}: its snapshot failed"),
                format!("{kept_key}: its snapshot failed"),
            ];
            runner.start_pass();
            let passing = runner.pass.as_ref().unwrap_or_else(|| {
                panic!("fetching {fetching}: the fetch keeps every root's store pass from starting")
            });
            assert_eq!(passing.builds.iter().collect::<Vec<_>>(), [&other]);
            assert_eq!(passing.left.iter().collect::<Vec<_>>(), [&replaced]);
            while !passing.handle.is_finished() {
                std::thread::yield_now();
            }
            runner.poll_pass().expect("the pass is joined");
            assert!(runner.pass.is_none(), "the pass is still held");
            assert_eq!(
                runner.upload_errors,
                [format!("{replaced}: its snapshot failed")],
                "fetching {fetching}: the poll clears the error of the root its pass left out, \
                 or keeps the error of the root its pass read"
            );
            drop(release);
            if let Some(fetch) = runner.fetch.take() {
                let _ = fetch.handle.join();
            }
            std::fs::remove_dir_all(&dir).expect("cleanup");
        }
    }

    #[test]
    fn a_build_whose_fetch_is_running_takes_no_verdict_and_no_copy() {
        let dir = crate::file::scratch("in-force-behind-fetch");
        let mut runner = runner(&dir);
        crate::file::private_dir(&crate::state::assignments(&dir)).expect("the copies");
        let commit = installed(&mut runner);
        let first = document(vec!["a".into()]);
        admit(&mut runner, &first, &commit);
        runner.latest = Some((first.clone(), commit.clone()));
        runner.compose().expect("the stint composes");
        assert_eq!(in_force(&runner), Some(&commit));
        let recorded = runner.state.assignment.clone();

        let (release, released) = std::sync::mpsc::channel::<()>();
        runner.fetch = Some(super::Fetching {
            commit: commit.clone(),
            handle: std::thread::spawn(move || {
                let _ = released.recv();
                Ok(())
            }),
        });
        let second = document(vec!["b".into()]);
        let pair = Pair::new(&commit.build, &second.profiles);
        runner.latest = Some((second.clone(), commit.clone()));
        runner.probe = Some(Probing {
            pair: pair.clone(),
            handle: finished(Ok(Verdict::Admitted)),
            stale: false,
        });
        runner.poll_probe().expect("the probe is joined");
        let kept = runner.probed.contains_key(&pair);
        admit(&mut runner, &second, &commit);
        runner.compose().expect("the stint composes");
        let serving = runner.assignment.as_ref().expect("a copy in force");
        let unchanged =
            serving.document.profiles == first.profiles && runner.state.assignment == recorded;
        release.send(()).expect("the fetch returns");
        let fetching = runner.fetch.take().expect("the fetch");
        let _ = fetching.handle.join();
        assert!(!kept, "a verdict that returns during the fetch is dropped");
        assert!(
            unchanged,
            "the copy in force and its recorded digest stay while its build is fetched"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_restart_admits_the_stored_pair_only_while_its_build_is_installed() {
        let dir = crate::file::scratch("restart-rebuilt");
        let mut first = runner(&dir);
        crate::file::private_dir(&crate::state::assignments(&dir)).expect("the copies");
        let commit = installed(&mut first);
        let read = document(vec!["a".into()]);
        admit(&mut first, &read, &commit);
        first.latest = Some((read.clone(), commit.clone()));
        first.compose().expect("the stint composes");
        let recorded = first.state.assignment.clone();
        let pair = Pair::new(&commit.build, &read.profiles);

        let mut restarted = runner(&dir);
        restarted.state.assignment = recorded.clone();
        restarted.load_copy().expect("the copy loads");
        assert_eq!(
            restarted.probed.get(&pair),
            Some(&Verdict::Admitted),
            "the pair of an installed build is admitted with no probe"
        );

        let replaced = Commit {
            campaign: crate::file::sha256(b"dd"),
            ..commit.clone()
        };
        crate::file::binary(&build::campaign(&dir, &commit.build), b"dd");
        let record = serde_json::to_vec(&replaced).expect("the commit record");
        crate::file::replace(&build::record(&dir, &commit.build), &record)
            .expect("the commit record");
        let mut restarted = runner(&dir);
        restarted.state.assignment = recorded.clone();
        restarted.load_copy().expect("the copy loads");
        assert_eq!(in_force(&restarted), Some(&commit), "the stored copy loads");
        restarted.latest = Some((read, replaced));
        restarted.compose().expect("the stint composes");
        assert_eq!(
            (in_force(&restarted), &restarted.state.assignment),
            (Some(&commit), &recorded),
            "a binary installed under the stored build waits for its own verdict"
        );
        assert!(!restarted.probed.contains_key(&pair));
        assert_eq!(
            asked(&mut restarted),
            Some(pair),
            "the runner asks the installed binary for its verdict"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_returned_fetch_drops_the_verdicts_and_the_retry_wait_of_its_build() {
        for returned in [Ok(()), Err("the fetch failed".to_owned())] {
            let dir = crate::file::scratch("fetch-drops-verdicts");
            let mut runner = runner(&dir);
            let commit = installed(&mut runner);
            let read = document(vec!["a".into()]);
            let pair = Pair::new(&commit.build, &read.profiles);
            let admitted = Pair::new(&commit.build, &["b".to_owned()]);
            let other = Pair::new(&crate::file::sha256(b"other"), &read.profiles);
            runner.latest = Some((read, commit.clone()));
            for kept in [&pair, &other] {
                runner.probed.insert(
                    kept.clone(),
                    Verdict::Refused("the archive is refused".to_owned()),
                );
            }
            runner.probed.insert(admitted.clone(), Verdict::Admitted);
            runner.probe_after = Some((pair.clone(), Instant::now() + Duration::from_secs(600)));
            runner.probe = Some(Probing {
                pair: pair.clone(),
                handle: finished(Ok(Verdict::Refused("the archive is refused".to_owned()))),
                stale: false,
            });
            runner.fetch = Some(super::Fetching {
                commit: commit.clone(),
                handle: finished(returned.clone()),
            });
            runner.poll_fetch().expect("the fetch is joined");
            assert_eq!(
                runner.probed.keys().collect::<Vec<_>>(),
                [&other],
                "each verdict of a tree the fetch may have replaced is dropped, a refusal \
                 and an admission alike, and another build's stays: {returned:?}"
            );
            assert!(
                runner.probe_after.is_none(),
                "the build's retry wait is dropped: {returned:?}"
            );
            runner.poll_probe().expect("the probe is joined");
            assert!(
                runner.probe.is_none() && !runner.probed.contains_key(&pair),
                "a probe that ran across the fetch is dropped: {returned:?}"
            );
            assert_eq!(
                asked(&mut runner),
                Some(pair),
                "the pair is probed again behind the returned fetch: {returned:?}"
            );

            let wait = Instant::now() + Duration::from_secs(600);
            runner.probe_after = Some((other.clone(), wait));
            runner.probe = Some(Probing {
                pair: other.clone(),
                handle: finished(Ok(Verdict::Admitted)),
                stale: false,
            });
            runner.fetch = Some(super::Fetching {
                commit,
                handle: finished(returned.clone()),
            });
            runner.poll_fetch().expect("the fetch is joined");
            assert_eq!(
                runner.probe_after,
                Some((other.clone(), wait)),
                "another build's retry wait stays: {returned:?}"
            );
            let probing = runner.probe.take().expect("another build's probe stays");
            assert_eq!(
                (&probing.pair, probing.stale),
                (&other, false),
                "another build's running probe keeps its verdict: {returned:?}"
            );
            let _ = probing.handle.join();
            std::fs::remove_dir_all(&dir).expect("cleanup");
        }
    }

    #[test]
    fn a_copy_in_force_whose_build_left_the_disk_starts_no_probe() {
        let dir = crate::file::scratch("probe-off-disk");
        let mut runner = runner(&dir);
        crate::file::private_dir(&crate::state::assignments(&dir)).expect("the copies");
        let commit = installed(&mut runner);
        let first = document(vec!["a".into()]);
        admit(&mut runner, &first, &commit);
        runner.latest = Some((first, commit.clone()));
        runner.compose().expect("the stint composes");
        assert_eq!(in_force(&runner), Some(&commit));
        let (copy, digest) = (runner.assignment.clone(), runner.state.assignment.clone());
        std::fs::remove_dir_all(build::dir(&dir, &commit.build)).expect("the build leaves");
        let second = document(vec!["b".into()]);
        runner.latest = Some((second.clone(), commit.clone()));
        assert_eq!(
            asked(&mut runner),
            None,
            "no probe starts on a build that is off the disk"
        );
        assert!(runner.probe_after.is_none(), "no retry wait is set");
        assert_eq!(runner.copy_error, None);
        admit(&mut runner, &second, &commit);
        runner.compose().expect("the stint composes");
        assert_eq!(
            (&runner.assignment, &runner.state.assignment),
            (&copy, &digest),
            "the copy in force stays with every field, under its recorded digest, though \
             the new document's pair is admitted"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_copy_in_force_whose_build_is_installed_stays_the_candidate() {
        let dir = crate::file::scratch("probe-in-force");
        let mut runner = runner(&dir);
        crate::file::private_dir(&crate::state::assignments(&dir)).expect("the copies");
        let commit = installed(&mut runner);
        let first = document(vec!["a".into()]);
        admit(&mut runner, &first, &commit);
        runner.latest = Some((first, commit.clone()));
        runner.compose().expect("the stint composes");
        let absent = Commit {
            build: crate::file::sha256(b"absent"),
            ..commit.clone()
        };
        let second = document(vec!["b".into()]);
        runner.latest = Some((second.clone(), absent));
        assert_eq!(
            asked(&mut runner),
            Some(Pair::new(&commit.build, &second.profiles)),
            "the build in force is asked about the new profiles while the named build is absent"
        );
        admit(&mut runner, &second, &commit);
        runner.compose().expect("the stint composes");
        assert_eq!(
            runner.assignment,
            Some(Assignment {
                document: second,
                commit
            }),
            "the new document takes force with the build in force"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_failed_fetch_delays_the_next_fetch_of_its_own_commit_alone() {
        let dir = crate::file::scratch("fetch-left");
        let mut runner = runner(&dir);
        let named = Commit {
            format: 1,
            commit: "a".repeat(40),
            build: crate::file::sha256(b"named"),
            campaign: crate::file::sha256(b"c"),
        };
        let left = Commit {
            build: crate::file::sha256(b"left"),
            ..named.clone()
        };
        runner.latest = Some((document(vec!["a".into()]), named.clone()));
        assign(&mut runner, 7);

        runner.fetch = Some(super::Fetching {
            commit: left,
            handle: finished(Err("the fetch failed".to_owned())),
        });
        runner.poll_fetch().expect("the fetch is joined");
        assert_eq!(runner.fetch_error.as_deref(), Some("the fetch failed"));
        assert!(
            runner.fetch_after.is_none(),
            "a fetch the documents left sets no wait for the commit they name"
        );

        let before = Instant::now();
        runner.fetch = Some(super::Fetching {
            commit: named,
            handle: finished(Err("the fetch failed".to_owned())),
        });
        runner.poll_fetch().expect("the fetch is joined");
        let after = runner
            .fetch_after
            .expect("a failed fetch of the named commit waits");
        let stint = Duration::from_secs(600);
        assert!(
            (before + stint..=Instant::now() + stint).contains(&after),
            "the wait is the latest document's stint of 600 s, beside a copy in force whose \
             stint is 7 s"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn a_probe_thread_the_system_refuses_is_named_and_waits_as_a_failed_probe_does() {
        let dir = crate::file::scratch("probe-thread-refused");
        let mut runner = runner(&dir);
        let commit = installed(&mut runner);
        runner.latest = Some((document(vec!["a".into()]), commit.clone()));
        kept_threads::starts::refuse_start_after(0, || {});
        runner.start_probe();
        assert!(runner.probe.is_none(), "no probe runs");
        let named = runner.copy_error.clone().expect("the refusal is named");
        let start = format!(
            "the profile probe of builds/{} gave no verdict: ",
            commit.build
        );
        assert!(named.starts_with(&start), "{named}");
        assert!(runner.probed.is_empty(), "no verdict is recorded");
        runner.start_probe();
        assert!(runner.probe.is_none(), "the failed pair waits");
        runner.latest = Some((document(vec!["b".into()]), commit));
        assert!(asked(&mut runner).is_some(), "another pair is probed");
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// While a probe runs, `compose` keeps the previous copy in force with
    /// `copy_error` unchanged, and `start_probe` retains the active probe.
    /// Once the latest document names a different profile set, the returned
    /// probe's verdict or error leaves `probed`, `copy_error` and the retry
    /// wait unchanged.
    #[test]
    fn a_probe_that_returns_for_a_pair_the_documents_left_is_dropped() {
        for returned in [
            Ok(Verdict::Refused(
                "profile b has no listed held bounds".to_owned(),
            )),
            Err("campaign sim capabilities exited 3: a failure".to_owned()),
        ] {
            let dir = crate::file::scratch("stale-probe");
            let mut runner = runner(&dir);
            crate::file::private_dir(&crate::state::assignments(&dir)).expect("the copies");
            let commit = installed(&mut runner);
            let first = document(vec!["a".into()]);
            admit(&mut runner, &first, &commit);
            runner.latest = Some((first, commit.clone()));
            runner.compose().expect("the stint composes");
            let previous = runner.assignment.clone();
            assert!(previous.is_some(), "the first copy is accepted");

            let second = document(vec!["b".into()]);
            let pair = Pair::new(&commit.build, &second.profiles);
            runner.latest = Some((second, commit.clone()));
            let (release, released) = std::sync::mpsc::channel::<()>();
            let verdict = returned.clone();
            runner.probe = Some(Probing {
                pair: pair.clone(),
                handle: std::thread::spawn(move || {
                    let _ = released.recv();
                    verdict
                }),
                stale: false,
            });
            runner.compose().expect("the stint composes");
            assert_eq!(runner.assignment, previous, "the previous copy stays");
            assert_eq!(runner.copy_error, None, "the error reads as before");

            let third = document(vec!["c".into()]);
            runner.latest = Some((third.clone(), commit.clone()));
            runner.start_probe();
            assert_eq!(
                runner.probe.as_ref().map(|probing| &probing.pair),
                Some(&pair),
                "one probe runs at a time"
            );
            admit(&mut runner, &third, &commit);
            release.send(()).expect("the probe returns");
            while !runner
                .probe
                .as_ref()
                .is_some_and(|probing| probing.handle.is_finished())
            {
                std::thread::sleep(Duration::from_millis(1));
            }
            runner.poll_probe().expect("the probe is joined");
            assert!(runner.probe.is_none(), "the poll took the probe's result");
            assert!(!runner.probed.contains_key(&pair), "{returned:?}");
            assert_eq!(runner.copy_error, None, "{returned:?}");
            assert!(runner.probe_after.is_none(), "{returned:?}");
            std::fs::remove_dir_all(&dir).expect("cleanup");
        }
    }

    #[test]
    fn a_probe_error_delays_the_next_probe_of_its_own_pair() {
        let dir = crate::file::scratch("probe-wait");
        let mut runner = runner(&dir);
        let commit = installed(&mut runner);
        let failed = document(vec!["a".into()]);
        let pair = Pair::new(&commit.build, &failed.profiles);
        runner.latest = Some((failed, commit.clone()));
        runner.probe = Some(Probing {
            pair,
            handle: finished(Err(
                "campaign sim capabilities exited 3: a failure".to_owned()
            )),
            stale: false,
        });
        runner.poll_probe().expect("the probe is joined");
        assert_eq!(
            runner.copy_error,
            Some(format!(
                "the profile probe of builds/{} gave no verdict: campaign sim capabilities \
                 exited 3: a failure",
                commit.build
            ))
        );
        runner.start_probe();
        assert!(runner.probe.is_none(), "the failed pair waits");
        let other = document(vec!["b".into()]);
        let wanted = Pair::new(&commit.build, &other.profiles);
        runner.latest = Some((other, commit));
        assert_eq!(asked(&mut runner), Some(wanted), "the other pair is probed");
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// The two ways `compose` refuses a copy.
    #[derive(Clone, Copy, Debug)]
    enum Refusal {
        TooLong,
        NotStored,
    }

    /// A copy that `compose` refuses leaves the previous copy in force, and
    /// every health record written until `compose` accepts a copy names the
    /// refusal, so the record states the assignment the runner works from
    /// and why. That holds for the record written in the poll that takes
    /// the next read's result and for the one a fetch writes when it ends
    /// in that poll. A read that fails adds its own error, and the next
    /// read that parses clears that error alone.
    #[test]
    fn a_refused_copy_stays_named_until_a_copy_is_accepted() {
        for refusal in [Refusal::TooLong, Refusal::NotStored] {
            let dir = crate::file::scratch(&format!("refused-copy-{refusal:?}"));
            let mut runner = runner(&dir);
            crate::file::private_dir(&crate::state::assignments(&dir)).expect("the copies");
            let commit = installed(&mut runner);
            let first = document(vec!["a".into()]);
            admit(&mut runner, &first, &commit);
            runner.latest = Some((first, commit.clone()));
            runner.compose().expect("the stint composes");
            let previous = runner
                .assignment
                .clone()
                .expect("the first copy is accepted");
            let recorded = runner.state.assignment.clone();
            let (next, blocked) = match refusal {
                Refusal::TooLong => {
                    let profile = "p".repeat(crate::assignment::PROFILE_MAX);
                    (document(vec![profile; 5_000]), None)
                }
                Refusal::NotStored => {
                    let next = document(vec!["c".into()]);
                    let copy = Assignment {
                        document: next.clone(),
                        commit: commit.clone(),
                    };
                    let bytes = serde_json::to_vec(&copy).expect("the copy encodes");
                    let digest = crate::file::sha256(&bytes);
                    let path = crate::state::assignment_path(&dir, &digest);
                    std::fs::create_dir(&path).expect("a directory at the copy's path");
                    (next, Some(path))
                }
            };
            let start = match &blocked {
                Some(path) => format!("{}: ", path.display()),
                None => "the stored copy would hold ".to_owned(),
            };
            runner.latest = Some((next.clone(), commit.clone()));
            admit(&mut runner, &next, &commit);
            runner.compose().expect("the stint composes");
            assert_eq!(
                runner.assignment.as_ref(),
                Some(&previous),
                "{refusal:?}: the previous copy stays in force"
            );
            assert_eq!(runner.state.assignment, recorded, "{refusal:?}");
            runner.write_health();
            let refused = health_record(&dir).assignment_error;
            assert!(
                refused
                    .as_deref()
                    .is_some_and(|error| error.starts_with(&start)),
                "{refusal:?}: {refused:?}"
            );
            // No upload of the record is due, so a poll starts no store call.
            runner.record_started = Some((Instant::now(), runner.stint_seconds()));
            let record = crate::health::path(&dir);

            // The heartbeat is due in the poll that takes the read's result.
            runner.docs = Some(finished(Ok((next.clone(), commit.clone()))));
            runner.health_written = None;
            std::fs::remove_file(&record).expect("the earlier record is removed");
            runner.tick().expect("the poll");
            assert!(runner.docs.is_none(), "the poll took the read's result");
            assert_eq!(
                health_record(&dir).assignment_error,
                refused,
                "{refusal:?}: the record written in the poll that takes the read's result"
            );

            // The heartbeat is not due again, and a fetch that ends in the
            // poll that takes a read's result writes the record.
            runner.docs = Some(finished(Ok((next.clone(), commit.clone()))));
            runner.fetch = Some(super::Fetching {
                commit: commit.clone(),
                handle: finished(Ok(())),
            });
            std::fs::remove_file(&record).expect("the earlier record is removed");
            runner.tick().expect("the poll");
            assert!(runner.docs.is_none(), "the poll took the read's result");
            assert!(runner.fetch.is_none(), "the poll took the fetch's result");
            assert_eq!(
                health_record(&dir).assignment_error,
                refused,
                "{refusal:?}: the record of a fetch that ends in that poll"
            );
            let probing = runner
                .probe
                .take()
                .expect("the poll probes the build again behind its returned fetch");
            let _ = probing.handle.join();
            admit(&mut runner, &next, &commit);

            runner.docs = Some(finished(Err("assignment.json: refused".to_owned())));
            runner.tick().expect("the poll");
            runner.write_health();
            assert_eq!(
                health_record(&dir).assignment_error,
                refused
                    .as_ref()
                    .map(|refused| format!("{refused}; assignment.json: refused")),
                "{refusal:?}: a failed read adds its error to the refusal"
            );
            runner.docs = Some(finished(Ok((next.clone(), commit.clone()))));
            runner.tick().expect("the poll");
            runner.write_health();
            assert_eq!(
                health_record(&dir).assignment_error,
                refused,
                "{refusal:?}: a read that parses clears the read's error alone"
            );

            let accepted = match blocked {
                Some(path) => {
                    std::fs::remove_dir(&path).expect("the copy's path is freed");
                    next
                }
                None => document(vec!["c".into()]),
            };
            admit(&mut runner, &accepted, &commit);
            runner.latest = Some((accepted.clone(), commit));
            runner.compose().expect("the stint composes");
            assert_eq!(
                runner
                    .assignment
                    .as_ref()
                    .map(|assignment| &assignment.document),
                Some(&accepted),
                "{refusal:?}: the copy is accepted"
            );
            runner.write_health();
            assert_eq!(
                health_record(&dir).assignment_error,
                None,
                "{refusal:?}: an accepted copy ends the refusal"
            );
            runner.docs = Some(finished(Err("assignment.json: refused".to_owned())));
            runner.tick().expect("the poll");
            runner.write_health();
            assert_eq!(
                health_record(&dir).assignment_error.as_deref(),
                Some("assignment.json: refused"),
                "{refusal:?}: a failed read is named by itself"
            );
            assert!(runner.record.is_none(), "the polls started no upload");
            std::fs::remove_dir_all(&dir).expect("cleanup");
        }
    }

    /// A stored copy that does not load is named until `compose` accepts a
    /// copy. A read that parses while its build is not on disk gives the
    /// runner no assignment, and the health record still names why.
    #[test]
    fn a_stored_copy_that_does_not_load_stays_named_until_a_copy_is_accepted() {
        let dir = crate::file::scratch("lost-copy");
        let mut runner = runner(&dir);
        crate::file::private_dir(&crate::state::assignments(&dir)).expect("the copies");
        let on_disk = installed(&mut runner);
        let absent = Commit {
            build: crate::file::sha256(b"absent"),
            ..on_disk.clone()
        };
        runner.state.assignment = Some(crate::file::sha256(b"lost"));
        runner.docs = Some(finished(Ok((document(vec!["a".into()]), absent))));
        runner.restore_assignment().expect("the runner starts");
        assert!(
            runner.assignment.is_none(),
            "no build is on disk for a copy"
        );
        runner.write_health();
        let named = health_record(&dir).assignment_error;
        assert!(
            named
                .as_deref()
                .is_some_and(|error| error.ends_with(" is missing")),
            "{named:?}"
        );
        let read = document(vec!["a".into()]);
        admit(&mut runner, &read, &on_disk);
        runner.latest = Some((read, on_disk));
        runner.compose().expect("the stint composes");
        assert!(runner.assignment.is_some(), "the copy is written again");
        runner.write_health();
        assert_eq!(health_record(&dir).assignment_error, None);
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_restart_waits_the_stint_in_force_and_the_read_documents_stint_with_no_copy() {
        let dir = crate::file::scratch("restart-wait");
        let mut runner = runner(&dir);
        assert_eq!(
            runner.restart_wait(),
            Duration::from_secs(60),
            "no copy and no document"
        );
        let commit = Commit {
            format: 1,
            commit: "a".repeat(40),
            build: crate::file::sha256(b"b"),
            campaign: crate::file::sha256(b"c"),
        };
        runner.latest = Some((document(vec!["a".into()]), commit));
        assert_eq!(
            runner.restart_wait(),
            Duration::from_secs(600),
            "no copy in force: the stint of the document read at start"
        );
        assign(&mut runner, 2);
        assert_eq!(
            runner.restart_wait(),
            Duration::from_secs(2),
            "the stint of the copy in force, beside a read document of 600 s"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_blocked_wait_beside_a_copy_in_force_ends_on_a_fetch_returned_during_it() {
        let dir = crate::file::scratch("blocked-wait");
        let mut runner = runner(&dir);
        assign(&mut runner, 600);
        runner.record_started = Some((Instant::now(), runner.stint_seconds()));
        runner.adopted = true;
        let short = Duration::from_millis(300);
        let began = Instant::now();
        runner
            .pause(Phase::Blocked, "a cause".to_owned(), short)
            .expect("the wait");
        assert!(
            began.elapsed() >= short,
            "a fetch or a verdict from before the wait ends no wait: {:?}",
            began.elapsed()
        );
        runner.fetch = Some(super::Fetching {
            commit: Commit {
                format: 1,
                commit: "a".repeat(40),
                build: crate::file::sha256(b"fetched"),
                campaign: crate::file::sha256(b"c"),
            },
            handle: finished(Ok(())),
        });
        let began = Instant::now();
        runner
            .pause(
                Phase::Blocked,
                "a cause".to_owned(),
                Duration::from_secs(10),
            )
            .expect("the wait");
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "a fetch that returns inside the wait ends it beside a copy in force: {:?}",
            began.elapsed()
        );
        assert!(runner.fetch.is_none() && runner.record.is_none());
        assert!(runner.fetched.is_some(), "the returned build is kept");
        let began = Instant::now();
        runner
            .pause(Phase::Blocked, "a cause".to_owned(), short)
            .expect("the wait");
        assert!(
            began.elapsed() >= short,
            "a kept fetched build ends a later wait, so the wake repeats: {:?}",
            began.elapsed()
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_blocked_wait_ends_on_a_verdict_returned_during_it() {
        let dir = crate::file::scratch("blocked-verdict");
        let mut runner = runner(&dir);
        let commit = installed(&mut runner);
        let read = document(vec!["a".into()]);
        runner.latest = Some((read.clone(), commit.clone()));
        runner.record_started = Some((Instant::now(), runner.stint_seconds()));
        let pair = Pair::new(&commit.build, &read.profiles);
        runner.probe = Some(Probing {
            pair: pair.clone(),
            handle: finished(Ok(Verdict::Admitted)),
            stale: false,
        });
        let began = Instant::now();
        runner
            .pause(
                Phase::Blocked,
                "a cause".to_owned(),
                Duration::from_secs(10),
            )
            .expect("the wait");
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "a verdict that returns inside the wait ends it: {:?}",
            began.elapsed()
        );
        assert_eq!(runner.probed.get(&pair), Some(&Verdict::Admitted));
        let short = Duration::from_millis(300);
        let began = Instant::now();
        runner
            .pause(Phase::Blocked, "a cause".to_owned(), short)
            .expect("the wait");
        assert!(
            began.elapsed() >= short,
            "a kept verdict ends a later wait, so the wake repeats: {:?}",
            began.elapsed()
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_pass_candidate_is_kept_when_any_retirement_condition_changed() {
        assert_eq!(
            applied(Forbidden::Nothing),
            (true, true),
            "a retirable root is marked and removed"
        );
        for forbidden in [
            Forbidden::Current,
            Forbidden::ConfirmedSince,
            Forbidden::AssignedBuild,
            Forbidden::Confirming,
            Forbidden::Pending,
            Forbidden::Locked,
            Forbidden::LineAfterStamp,
            Forbidden::CursorAfterStamp,
            Forbidden::CursorReplacedAtItsTime,
            Forbidden::SweepAfterStamp,
            Forbidden::FindingAfterStamp,
            Forbidden::StateLocked,
        ] {
            assert_eq!(
                applied(forbidden),
                (false, false),
                "{forbidden:?} keeps the root"
            );
        }
    }
}
