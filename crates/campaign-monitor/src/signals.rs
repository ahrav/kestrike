//! Detectors that turn one snapshot and its history into [`Signal`]s.
//! Detector arithmetic on snapshot and history values saturates or is
//! checked, so no value from either source panics or wraps a comparison.

use std::collections::{BTreeMap, BTreeSet};

use crate::history::Sample;
use crate::outcome::{Domain, Outcome};
use crate::parallel;
use crate::snapshot::{Controller, Job, JobState, Join, Snapshot};
use crate::source::shell_quote;

/// How urgent a signal is. Declaration order is most severe first, so the
/// derived `Ord` sorts `Critical` first and `min()` is the worst signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Critical,
    Warning,
    Info,
}

impl Severity {
    pub fn name(self) -> &'static str {
        match self {
            Self::Critical => "critical",
            Self::Warning => "warning",
            Self::Info => "info",
        }
    }
}

/// One finding of one detector. `detector` names it: `failure-group`,
/// `held-record`, `triage`, `seed-sensitive`, `undersized-counts`,
/// `outcome`, `stuck-attempt`, `idle-queue`, `space`, `throttling` or
/// `probes`. `subjects` holds identifiers only, by detector: finding ids
/// for `failure-group` and `triage`; `space`, `config.json`,
/// `probes/<entry>`, `jobs/<id>` and finding ids for `held-record`; a JSON
/// array of campaign, profile, build and variant for `seed-sensitive`; job
/// ids for `undersized-counts` and `outcome`; attempt ids, or the job id of
/// an unnamed attempt, for `stuck-attempt`; none for `idle-queue`, `space`,
/// `throttling` and `probes`. Title, detail and subjects carry snapshot
/// text unfiltered, so a renderer filters control characters. `group` is the
/// [key](crate::snapshot::FailureGroup::key) of the group that a
/// `failure-group` signal reports, as fetched and never shown: it stays the same
/// when the group's findings change, and tells two groups apart whose findings
/// read alike. Another signal has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signal {
    pub severity: Severity,
    pub domain: Domain,
    pub detector: &'static str,
    pub title: String,
    pub detail: String,
    pub subjects: Vec<String>,
    pub group: Option<String>,
}

impl Signal {
    /// Stable across polls while the detector and its sorted subjects stay
    /// the same; a signal without subjects keys on its detector alone. Each
    /// subject's length is hashed before its bytes, so distinct subject
    /// lists hash distinct byte streams.
    pub fn key(&self) -> String {
        let mut subjects: Vec<&str> = self.subjects.iter().map(String::as_str).collect();
        subjects.sort_unstable();
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for subject in subjects {
            let length = (subject.len() as u64).to_le_bytes();
            for byte in length.iter().chain(subject.as_bytes()) {
                hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        format!("{}:{hash:016x}", self.detector)
    }
}

/// The inputs every detector reads. `history` holds samples of the
/// snapshot's state directory read on the snapshot's host, oldest first;
/// detectors neither sort nor check it. [`Context::new`] computes
/// `outcomes`, one per job in snapshot order.
pub struct Context<'a> {
    pub snapshot: &'a Snapshot,
    pub history: &'a [Sample],
    pub outcomes: Vec<(&'a Job, Outcome)>,
}

impl<'a> Context<'a> {
    pub fn new(snapshot: &'a Snapshot, history: &'a [Sample]) -> Self {
        let outcomes = parallel::runs(&snapshot.jobs, JOBS_PER_THREAD, |jobs| {
            jobs.iter()
                .map(|job| (job, Outcome::of_job(job)))
                .collect::<Vec<_>>()
        })
        .concat();
        Self {
            snapshot,
            history,
            outcomes,
        }
    }

    /// The samples that the NEW marker compares against: the newest one at
    /// least [`BASELINE_MS`] older than the snapshot, else the oldest one older
    /// than it, and the last one older than it. A group that either one lacks is
    /// NEW. By the last sample alone the next poll of any reader of the history
    /// would end the marker for all; by the other one alone a group that was
    /// resolved and failed again within the hour would have none. The distance is
    /// one of snapshot stamps: a gap between samples or a repeated snapshot keeps
    /// a group NEW for longer on the wall clock, and a reset or a full history
    /// that reaches back less far ends it sooner. None where no sample is older or
    /// the last one is newer than the snapshot.
    fn earlier(&self) -> [Option<&Sample>; 2] {
        let now = self.snapshot.observed_ms;
        if self
            .history
            .last()
            .is_some_and(|sample| sample.observed_ms > now)
        {
            return [None; 2];
        }
        let older = self.history.partition_point(|held| held.observed_ms < now);
        let older = &self.history[..older];
        let baseline = older
            .iter()
            .rev()
            .find(|sample| now.saturating_sub(sample.observed_ms) >= BASELINE_MS)
            .or_else(|| older.first());
        [baseline, older.last()]
    }
}

type Detector = fn(&Context) -> Vec<Signal>;

/// Every detector, in the order [`detect`] runs them. Each reads a
/// [`Context`] under its history precondition.
pub const DETECTORS: &[Detector] = &[
    failure_groups,
    held_records,
    triage,
    seed_sensitive,
    undersized_counts,
    outcomes,
    stuck_attempts,
    idle_queue,
    space,
    throttling,
    probes,
];

/// Unsettled jobs warn at once when no visible controller holds the state
/// directory; otherwise a queue with nothing running warns once no attempt
/// finished this long.
const IDLE_MS: u64 = 600_000;
/// Running attempts raise `stuck-attempt` when their age exceeds the
/// configured wall limit plus `STUCK_GRACE_MS`.
const STUCK_GRACE_MS: u64 = 60_000;
/// The least age of the history sample that a fill projection compares
/// against, and of the one the NEW marker prefers.
const BASELINE_MS: u64 = 3_600_000;
/// A projected fill within this long raises a space warning.
const FILL_HORIZON_MS: u64 = 24 * 3_600_000;
/// The most items [`list`] names before it prints the total.
const LISTED: usize = 6;
/// Free space below this is critical.
const LOW_SPACE: u64 = 5 << 30;
/// An attempt whose throttled time exceeds `1 / THROTTLE_RATIO` of its CPU
/// usage time counts as throttled.
const THROTTLE_RATIO: u64 = 4;
/// Retained probe directories at and past this count raise a signal.
const MANY_PROBES: u64 = 1000;

/// The jobs per thread that outcome, matrix and totals runs aim for, and
/// the job count from which [`detect`] runs its detectors on more than one
/// thread.
pub(crate) const JOBS_PER_THREAD: usize = 1024;

/// Runs every detector over `snapshot` and `history`, on up to eight
/// threads once the snapshot holds 1024 jobs. `history` holds samples of
/// the same state directory read on the same host, oldest first
/// as [`History::samples`](crate::history::History::samples) returns it.
/// Signals sort by severity, then triage signals ahead of others of
/// equal severity, then by domain in [`Domain`] declaration order, then by
/// title.
pub fn detect(snapshot: &Snapshot, history: &[Sample]) -> Vec<Signal> {
    let context = Context::new(snapshot, history);
    let least = if snapshot.jobs.len() < JOBS_PER_THREAD {
        DETECTORS.len()
    } else {
        1
    };
    let mut signals: Vec<Signal> = parallel::runs(DETECTORS, least, |detectors| {
        detectors
            .iter()
            .flat_map(|detector| detector(&context))
            .collect::<Vec<_>>()
    })
    .concat();
    signals.sort_by(|a, b| {
        (a.severity, a.detector != "triage", a.domain, &a.title).cmp(&(
            b.severity,
            b.detector != "triage",
            b.domain,
            &b.title,
        ))
    });
    signals
}

fn signal(
    severity: Severity,
    domain: Domain,
    detector: &'static str,
    title: String,
    detail: String,
    subjects: Vec<String>,
) -> Signal {
    Signal {
        severity,
        domain,
        detector,
        title,
        detail,
        subjects,
        group: None,
    }
}

fn list<T: ToString>(items: impl IntoIterator<Item = T>) -> String {
    let mut items = items.into_iter();
    let shown: Vec<String> = items
        .by_ref()
        .take(LISTED)
        .map(|item| item.to_string())
        .collect();
    let rest = items.count();
    if rest > 0 {
        format!("{}, ... ({} total)", shown.join(", "), shown.len() + rest)
    } else {
        shown.join(", ")
    }
}

/// Jobs whose outcome is final or awaits its next attempt, which the
/// count and outcome detectors read so an admitted stop is reported by
/// exactly one of them.
fn settled_or_waiting<'a>(context: &'a Context) -> impl Iterator<Item = &'a (&'a Job, Outcome)> {
    context
        .outcomes
        .iter()
        .filter(|(job, _)| matches!(job.state, JobState::Settled | JobState::Waiting))
}

/// The domain of each finding kind that the supervisor writes. The
/// held-record detector reports a finding with any other kind.
fn kind_domain(kind: &str) -> Option<Domain> {
    Some(match kind {
        "violation" | "unsuccessful" => Domain::Service,
        "panic" | "abort" | "harness" | "engine" | "inconclusive" | "incomplete" => {
            Domain::Simulator
        }
        "watchdog" => Domain::Host,
        "truncated" => Domain::Campaign,
        _ => return None,
    })
}

/// The finding kinds of [`kind_domain`] whose findings and groups are also
/// held against each other, by [`unpaired`]. One of another kind raises nothing
/// for it.
const PAIRED: [&str; 4] = ["engine", "unsuccessful", "inconclusive", "incomplete"];

/// The findings of the kinds in [`PAIRED`] on which the finding rows and the
/// failure groups disagree, in id order. They agree where each verified row
/// stands in exactly one group of its kind, each finding of a group has a row of
/// that kind, and the group's `unresolved` counts those of its findings that are
/// not resolved, as the supervisor writes the two. A group with another count is
/// in doubt whole.
fn unpaired(snapshot: &Snapshot) -> BTreeSet<&str> {
    let mut rows: BTreeMap<(&str, &str), bool> = BTreeMap::new();
    for row in &snapshot.findings {
        if let Some(kind) = row.kind().filter(|kind| PAIRED.contains(kind)) {
            *rows.entry((kind, &row.id)).or_default() |= !row.resolved;
        }
    }
    let mut placed: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    let mut apart = BTreeSet::new();
    for group in &snapshot.failure_groups {
        let kind = group.kind.as_str();
        if !PAIRED.contains(&kind) {
            continue;
        }
        let open = |id: &&String| rows.get(&(kind, id.as_str())) == Some(&true);
        let counted = group.findings.iter().filter(open).count() as u64 == group.unresolved;
        for id in &group.findings {
            *placed.entry((kind, id)).or_default() += 1;
            if !counted || !rows.contains_key(&(kind, id.as_str())) {
                apart.insert(id.as_str());
            }
        }
    }
    let astray = rows.keys().filter(|row| placed.get(row) != Some(&1));
    apart.extend(astray.map(|(_, id)| *id));
    apart
}

/// `failure_groups` emits one critical signal per unresolved failure group
/// with a recognized kind. A group is NEW when one of the samples that
/// [`Context::earlier`] gives lacks the group's key.
fn failure_groups(context: &Context) -> Vec<Signal> {
    let earlier = context.earlier();
    let state = shell_quote(&context.snapshot.state);
    context
        .snapshot
        .failure_groups
        .iter()
        .filter(|group| group.unresolved > 0)
        .filter_map(|group| {
            let domain = kind_domain(&group.kind)?;
            let key = group.key();
            let mut earlier = earlier.into_iter().flatten();
            let new = earlier.any(|sample| !sample.identities.contains(&key));
            let named = || group.cause.as_deref().unwrap_or(&group.kind).to_owned();
            let (cause, shared, joined) = match group.join() {
                Join::Place { build, place } => (
                    format!("{} at {place}", group.kind),
                    format!("at one place of build {build}"),
                    true,
                ),
                Join::Profile { build, .. } => {
                    (named(), format!("of one profile of build {build}"), true)
                }
                Join::Identity(_) => (named(), "with one failure identity".to_owned(), false),
                Join::Finding(_) => (
                    named(),
                    "under the first one's id, with no failure identity,".to_owned(),
                    false,
                ),
            };
            let first = (group.reason.as_deref().filter(|_| joined))
                .map(|reason| format!("; the first reads `{reason}`"))
                .unwrap_or_default();
            let at = group
                .failure_virtual_us
                .map(|us| format!(" at virtual_us {us}"))
                .unwrap_or_default();
            let runs: BTreeSet<u64> = group.runs.iter().copied().collect();
            let mut found = signal(
                Severity::Critical,
                domain,
                "failure-group",
                format!(
                    "{}{cause} in {}",
                    if new { "NEW " } else { "" },
                    list(&group.profiles)
                ),
                format!(
                    "{} unresolved of {} finding(s) {shared} across {} {}{at}{first}. \
                     Replay with `campaign triage --state {state} --cgroup-root <dir> --from-run \
                     <finding> --step replay`, or set CAMPAIGN_CGROUP_ROOT in place of \
                     --cgroup-root; dispose with `campaign dispose --state {state} --finding \
                     <finding> --disposition <disposition> --evidence <path>`.",
                    group.unresolved,
                    group.findings.len(),
                    if runs.len() == 1 { "run" } else { "runs" },
                    list(&runs),
                ),
                group.findings.clone(),
            );
            found.group = Some(key);
            Some(found)
        })
        .collect()
}

/// A job the held-record detector reports: a held outcome, a held attempt
/// history or pin, or an attempt row that is held, unnumbered, unnamed,
/// carries a held sim artifact, or whose own outcome is held.
fn held_job(job: &Job, outcome: &Outcome) -> bool {
    outcome.is_held()
        || job.attempts_held.is_some()
        || job.pin.as_ref().is_some_and(|pin| pin.held.is_some())
        || job.attempts.iter().any(|row| {
            row.held.is_some()
                || row.number.is_none_or(|number| number == 0)
                || row.attempt.is_none()
                || row.sim.as_ref().is_some_and(|sim| sim.held.is_some())
                || Outcome::of_attempt(row).is_held()
        })
}

fn held_records(context: &Context) -> Vec<Signal> {
    let snapshot = context.snapshot;
    let mut subjects = Vec::new();
    if snapshot.space.is_none() {
        subjects.push("space".to_owned());
    }
    if snapshot.config.as_ref().is_some_and(|config| {
        config.held.is_some() || snapshot.config_value("wall").is_none_or(|wall| wall == 0)
    }) {
        subjects.push("config.json".to_owned());
    }
    for probe in &snapshot.held_probes {
        subjects.push(format!("probes/{}", probe.entry));
    }
    for (job, outcome) in &context.outcomes {
        if held_job(job, outcome) {
            subjects.push(format!("jobs/{}", job.id));
        }
    }
    let mut described = subjects.clone();
    for finding in &snapshot.findings {
        let reason = match (&finding.held, &finding.verified) {
            (Some(reason), _) => reason.as_str(),
            (None, None) => "neither verified nor held",
            (None, Some(_)) if finding.profile().is_none() => "verified record lacks its profile",
            (None, Some(_)) if finding.kind().and_then(kind_domain).is_none() => {
                "verified record lacks a known finding kind"
            }
            (None, Some(_)) => continue,
        };
        subjects.push(finding.id.clone());
        described.push(format!("{} ({reason})", finding.id));
    }
    let unknown = (snapshot.failure_groups.iter())
        .filter(|group| kind_domain(&group.kind).is_none())
        .flat_map(|group| &group.findings)
        .map(|id| (id.as_str(), "failure group lacks a known kind"));
    let apart =
        (unpaired(snapshot).into_iter()).map(|id| (id, "failure groups and finding rows disagree"));
    let mut listed: BTreeSet<&str> = subjects.iter().map(String::as_str).collect();
    let mut members = Vec::new();
    for (id, reason) in unknown.chain(apart) {
        if listed.insert(id) {
            members.push(id.to_owned());
            described.push(format!("{id} ({reason})"));
        }
    }
    subjects.extend(members);
    if subjects.is_empty() {
        return Vec::new();
    }
    vec![signal(
        Severity::Critical,
        Domain::Campaign,
        "held-record",
        format!(
            "{} record(s) fail the read rule or await capture",
            subjects.len()
        ),
        format!("Held rows carry no verified outcome: {}", list(&described)),
        subjects,
    )]
}

/// The `limit_hit` labels the producer writes.
const LIMITS: [&str; 8] = [
    "output-limit",
    "cpu-limit",
    "pid-limit",
    "oom",
    "mixed-limits",
    "watchdog",
    "file-size-limit",
    "stream-output-cap",
];

fn triage(context: &Context) -> Vec<Signal> {
    let mut signals = Vec::new();
    for finding in &context.snapshot.findings {
        if finding.verified.is_none() {
            continue;
        }
        let profile = finding.profile().unwrap_or("?");
        let state = finding.triage_state();
        if finding.resolved && state != "held" {
            continue;
        }
        let (severity, domain, title) = match state {
            "held" => (
                Severity::Critical,
                Domain::Campaign,
                format!("triage history held for {profile}"),
            ),
            "diverged" | "unreproduced" => (
                Severity::Critical,
                Domain::Simulator,
                format!("replay {state} for {profile}: the run is not deterministic"),
            ),
            "insufficient-evidence" => (
                Severity::Warning,
                Domain::Simulator,
                format!("triage lacks evidence for {profile}"),
            ),
            "stalled" => (
                Severity::Warning,
                Domain::Campaign,
                format!("triage stalled for {profile}"),
            ),
            _ => match finding.limit_hit() {
                Some(limit) if LIMITS.contains(&limit) => (
                    Severity::Warning,
                    Domain::Host,
                    format!("triage of {profile} hit {limit}"),
                ),
                _ => continue,
            },
        };
        let beside = finding.step_of_bare_wait().map_or(String::new(), |step| {
            let limit = (finding.limit_hit())
                .map(|limit| format!(" and hit {limit}"))
                .unwrap_or_default();
            format!("; its wait gives no reason, and its last step reads {step}{limit}")
        });
        signals.push(signal(
            severity,
            domain,
            "triage",
            title,
            format!("finding {}{beside}", finding.id),
            vec![finding.id.clone()],
        ));
    }
    signals
}

fn settled<'a>(context: &'a Context) -> impl Iterator<Item = &'a (&'a Job, Outcome)> {
    context
        .outcomes
        .iter()
        .filter(|(job, _)| job.state == JobState::Settled)
}

/// A control of a calibration, which fails on purpose, and whose runs the
/// verdict of that calibration judges. The supervisor keeps the campaign
/// `calibration` for them and admits the class `control` in no other, so a row
/// of that class in another campaign contradicts itself and is no control here.
/// Nor is one whose `purpose` is another one, or whose settled result is not
/// borne out by the finish of the attempt that it names: that finish has to stand,
/// with the class of the result, and with its exit and its signal where both
/// records hold them.
fn is_control(job: &Job) -> bool {
    let purpose = job.purpose.as_ref();
    let finished = job.outcome_attempt().and_then(|row| row.finished.as_ref());
    let same = |a: Option<u64>, b: Option<u64>| a.zip(b).is_none_or(|(a, b)| a == b);
    job.class.as_deref() == Some("control")
        && job.campaign == "calibration"
        && purpose.is_none_or(|purpose| purpose == "calibration")
        && job.result.as_ref().is_none_or(|result| {
            finished.is_some_and(|finish| {
                result.class.as_ref() == Some(&finish.class)
                    && same(result.exit, finish.exit)
                    && same(result.signal, finish.signal)
            })
        })
}

/// Whether `job` is a control that ended `unsuccessful` as it has to. No
/// snapshot says under which rule a control has to end, so these are the two
/// that the README names, each under its own rule as the supervisor's
/// `calibration/controls.rs` declares it and a summary cuts it at 41 bytes.
fn planted(job: &Job, outcome: &Outcome) -> bool {
    is_control(job)
        && matches!(
            (job.profile.as_str(), outcome.label.as_str()),
            (
                "cluster-late-leak",
                "unsuccessful: a healed owner kept the resources of fini"
            ) | (
                "cluster-version-end",
                "unsuccessful: a key's version counter reached its end"
            )
        )
}

/// The runs of each outcome.
type Ends<'a> = BTreeMap<&'a Outcome, BTreeSet<u64>>;

/// A run that has a seed: the seed, the outcome and the run's number.
type Seeded<'a> = (u64, &'a Outcome, u64);

fn ends(outcomes: &Ends) -> String {
    let ends = (outcomes.iter())
        .map(|(outcome, runs)| format!("{} in runs {}", outcome.label, list(runs)))
        .collect::<Vec<_>>();
    ends.join("; ")
}

/// What `seeded`, the runs with a seed of a workload that has `outcomes`
/// outcomes, say of the seed: the title behind the profile's name, and a
/// sentence for the detail. A seed that has two outcomes comes first, the
/// lowest one of several: it shows that something else than the seed made a
/// difference, which an outcome under another seed does not take back. The
/// sentence names no cause, since the input of a target, the host and the form
/// of a fork are not compared. Else two outcomes under two seeds are a change
/// with the seed. Where fewer than two outcomes have a run with a seed, no seed
/// tells them apart.
fn by_seed(outcomes: usize, mut seeded: Vec<Seeded>) -> (String, String) {
    seeded.sort_unstable();
    let mut repeated = seeded
        .chunk_by(|a, b| a.0 == b.0)
        .filter(|runs| runs[0].1 != runs[runs.len() - 1].1);
    if let Some(runs) = repeated.next() {
        let seed = runs[0].0;
        let mut under = Ends::new();
        for &(_, outcome, run) in runs {
            under.entry(outcome).or_default().insert(run);
        }
        let numbers: BTreeSet<u64> = runs.iter().map(|&(_, _, run)| run).collect();
        let others: Vec<u64> = repeated.map(|runs| runs[0].0).collect();
        let others = if others.is_empty() {
            String::new()
        } else {
            format!(
                " More than one outcome also under seed(s) {}.",
                list(others)
            )
        };
        return (
            format!(
                ": seed {seed} has {} outcomes in runs {}",
                under.len(),
                list(numbers)
            ),
            format!(
                ". Seed {seed}: {}. The seed is the same, so it is not what differs.{others}",
                ends(&under)
            ),
        );
    }
    let told = seeded.iter().map(|&(_, outcome, _)| outcome);
    if told.collect::<BTreeSet<_>>().len() > 1 {
        return (" changes outcome with the seed".to_owned(), String::new());
    }
    (
        format!(" has {outcomes} outcomes, and a run lacks its seed"),
        ". A run without a seed does not tell whether the seed made the difference.".to_owned(),
    )
}

/// Emits a signal for each workload whose settled runs end in more than one
/// outcome, with what [`by_seed`] reads from their seeds. A control has to fail
/// and can fail in two ways in two runs, so two failures of one raise nothing.
/// An inconclusive run shows no failure, so it keeps the signal. Where one of
/// its runs passed, the signal is a warning of that pass, which no other one
/// reports. A workload is a control here where each of the runs compared is
/// one, and its title then names its ends and no seed.
fn seed_sensitive(context: &Context) -> Vec<Signal> {
    type Workload<'a> = (&'a str, &'a str, &'a str, &'a str);
    type Runs<'a> = (bool, Ends<'a>, Vec<Seeded<'a>>);
    let mut by_workload: BTreeMap<Workload, Runs> = BTreeMap::new();
    for (job, outcome) in settled(context) {
        let Some(run) = job.run else {
            continue;
        };
        if outcome.admitted_stop().is_some()
            || outcome.is_held()
            || outcome.domain == Some(Domain::Chaos)
        {
            continue;
        }
        let (control, outcomes, seeded) = by_workload
            .entry((&job.campaign, &job.profile, &job.build, &job.variant))
            .or_insert((true, Ends::new(), Vec::new()));
        *control &= is_control(job);
        outcomes.entry(outcome).or_default().insert(run);
        seeded.extend(job.seed.map(|seed| (seed, outcome, run)));
    }
    let mut signals = Vec::new();
    for ((campaign, profile, build, variant), (control, outcomes, seeded)) in by_workload {
        let passed = outcomes.keys().any(|outcome| outcome.is_pass());
        let inconclusive = outcomes.keys().any(|outcome| outcome.is_inconclusive());
        if outcomes.len() < 2 || control && !passed && !inconclusive {
            continue;
        }
        let domain = outcomes
            .keys()
            .filter_map(|outcome| outcome.domain)
            .min()
            .unwrap_or(Domain::Simulator);
        let severity = if control && passed || domain == Domain::Service {
            Severity::Warning
        } else {
            Severity::Info
        };
        let (told, seeds) = by_seed(outcomes.len(), seeded);
        let (title, meant) = if control {
            let failed = outcomes
                .keys()
                .any(|outcome| !outcome.is_pass() && !outcome.is_inconclusive());
            let seen = match (passed, failed) {
                (true, true) => "passed in one run and failed in another",
                (true, false) => "passed in one run and was inconclusive in another",
                (false, true) => "failed in one run and was inconclusive in another",
                (false, false) => "was inconclusive in two ways",
            };
            let meant = if passed {
                "a control has to fail, so its pass was not meant; "
            } else {
                "a control has to fail, and an inconclusive run does not show that it did; "
            };
            (format!("control {profile} {seen}"), meant)
        } else {
            (format!("{profile}{told}"), "")
        };
        signals.push(signal(
            severity,
            domain,
            "seed-sensitive",
            title,
            format!(
                "{meant}campaign {campaign}, build {build}, variant {variant}: {}{seeds}",
                ends(&outcomes)
            ),
            vec![serde_json::json!([campaign, profile, build, variant]).to_string()],
        ));
    }
    signals
}

fn undersized_counts(context: &Context) -> Vec<Signal> {
    let mut by_stop: BTreeMap<(&str, &Outcome), Vec<&str>> = BTreeMap::new();
    for (job, outcome) in settled_or_waiting(context) {
        if outcome.admitted_stop().is_some() {
            by_stop
                .entry((&job.profile, outcome))
                .or_default()
                .push(&job.id);
        }
    }
    by_stop
        .into_iter()
        .map(|((profile, outcome), jobs)| {
            let advice = match outcome.admitted_limit() {
                Some(limit) => format!("raise `{limit}` at admit"),
                None => "raise `records` and `bytes` together with `turns` at admit".to_owned(),
            };
            signal(
                Severity::Warning,
                Domain::Campaign,
                "undersized-counts",
                format!("{profile}: {} in {} job(s)", outcome.label, jobs.len()),
                format!(
                    "The admitted counts end the run before its verdict; {advice}. These jobs \
                     prove nothing about the service."
                ),
                jobs.into_iter().map(str::to_owned).collect(),
            )
        })
        .collect()
}

/// Dedicated detectors report findings minted on `job.outcome_attempt()`,
/// violations, held outcomes, and admitted stops. A finding covers the
/// attempt it names. A control that ended as it has to ([`planted`]) raises
/// nothing here.
fn outcomes(context: &Context) -> Vec<Signal> {
    let mut groups: BTreeMap<(Domain, &Outcome), Vec<&Job>> = BTreeMap::new();
    for (job, outcome) in settled_or_waiting(context) {
        let Some(domain) = outcome.domain else {
            continue;
        };
        let found = job
            .outcome_attempt()
            .is_some_and(|row| row.finding.is_some() && row.finding == row.attempt);
        let covered = found
            || planted(job, outcome)
            || outcome.is_violation()
            || outcome.is_held()
            || outcome.admitted_stop().is_some();
        if !covered {
            groups.entry((domain, outcome)).or_default().push(job);
        }
    }
    groups
        .into_iter()
        .map(|((domain, outcome), jobs)| {
            let severity = match domain {
                Domain::Simulator if !outcome.is_inconclusive() => Severity::Critical,
                Domain::Campaign => Severity::Critical,
                Domain::Service | Domain::Host => Severity::Warning,
                Domain::Simulator | Domain::Chaos => Severity::Info,
            };
            let label = &outcome.label;
            let profiles: BTreeSet<&str> = jobs.iter().map(|job| job.profile.as_str()).collect();
            signal(
                severity,
                domain,
                "outcome",
                format!("{label} in {} job(s)", jobs.len()),
                format!("profiles {}", list(profiles)),
                jobs.iter().map(|job| job.id.clone()).collect(),
            )
        })
        .collect()
}

fn stuck_attempts(context: &Context) -> Vec<Signal> {
    let Some(wall) = context
        .snapshot
        .config_value("wall")
        .filter(|wall| *wall > 0)
    else {
        return Vec::new();
    };
    let limit_ms = wall.saturating_mul(1000).saturating_add(STUCK_GRACE_MS);
    let now = context.snapshot.observed_ms;
    context
        .outcomes
        .iter()
        .filter(|(job, outcome)| job.state == JobState::Running && !held_job(job, outcome))
        .filter_map(|(job, _)| {
            let row = job.attempts.last()?;
            let age = now.saturating_sub(row.started_ms.or(row.intent_ms)?);
            (age > limit_ms).then(|| {
                signal(
                    Severity::Critical,
                    Domain::Campaign,
                    "stuck-attempt",
                    format!("{} attempt running {}", job.profile, duration(age)),
                    format!(
                        "The configured wall limit is {wall} s; an attempt this far past it \
                         likely means the controller stopped or custody lost the attempt, \
                         unless a long kill wait or evidence publication is still draining. \
                         Check the controller process and the cgroup root."
                    ),
                    vec![row.attempt.clone().unwrap_or_else(|| job.id.clone())],
                )
            })
        })
        .collect()
}

fn idle_queue(context: &Context) -> Vec<Signal> {
    let jobs = &context.snapshot.jobs;
    let controller = context.snapshot.controller();
    if let Some(Controller::None { shared }) = controller {
        let unsettled = jobs
            .iter()
            .filter(|job| job.state.needs_controller())
            .count();
        if unsettled == 0 {
            return Vec::new();
        }
        let lock = if shared {
            "Only report snapshots hold the state directory's lock; wait until they finish."
        } else {
            "No visible process holds the state directory's lock."
        };
        // A limit also ends `dispatch` with jobs still queued, and the next
        // start meets the same limit, so the start comes last. Only the
        // report decides which limit: what a start needs of the disk turns on
        // facts the snapshot lacks. `paused` keeps a limit that cleared within
        // the window, so `state` comes first.
        let detail = format!(
            "{lock} Where a dispatch window ended with jobs still queued, read its report first: \
             `state` says why it ended, `paused` names each limit that it met, such as `disk` or \
             `archive`, also one that it passed, `refusals` one such as `backlog`, and `unfit` a \
             job too large to start. Clear a hold that still applies, then start `campaign \
             dispatch`, or `campaign calibrate` for the jobs of a calibration, which no dispatch \
             starts."
        );
        return vec![signal(
            Severity::Warning,
            Domain::Campaign,
            "idle-queue",
            format!("{unsettled} unsettled job(s) and no visible controller runs"),
            detail,
            Vec::new(),
        )];
    }
    let queued = jobs
        .iter()
        .filter(|job| job.state.awaits_controller())
        .count();
    if queued == 0 {
        return Vec::new();
    }
    let running = jobs.iter().any(|job| {
        job.state == JobState::Running
            && job
                .attempts
                .last()
                .is_some_and(|row| row.finished_ms.is_none())
    });
    if running {
        return Vec::new();
    }
    // A finish dated past the observation can have come while the snapshot
    // was read, so a little ahead counts as recent. One dated further ahead
    // can be left by a clock that stepped back. The stamps do not tell the
    // two apart, and the bound between them is a tolerance.
    let now = context.snapshot.observed_ms;
    let last = jobs
        .iter()
        .flat_map(|job| job.attempts.iter())
        .filter_map(|row| row.finished_ms)
        .filter(|&finished| finished <= now.saturating_add(IDLE_MS))
        .max();
    let idle = last.map(|last| now.saturating_sub(last));
    if idle.is_some_and(|idle| idle < IDLE_MS) {
        return Vec::new();
    }
    let since = idle.map_or(
        "no finish is dated before this snapshot".to_owned(),
        |idle| format!("no attempt finished in {}", duration(idle)),
    );
    let advice = if matches!(controller, Some(Controller::Running(_))) {
        "a controller holds the state directory, so check that it is making progress"
    } else {
        "check that a dispatch window is running"
    };
    vec![signal(
        Severity::Warning,
        Domain::Campaign,
        "idle-queue",
        format!("{queued} job(s) wait and nothing runs"),
        format!("{since}; {advice}."),
        Vec::new(),
    )]
}

fn space(context: &Context) -> Vec<Signal> {
    let snapshot = context.snapshot;
    let Some(space) = snapshot.space else {
        return Vec::new();
    };
    let free = space.free_bytes;
    if space.free_inodes == 0 {
        return vec![signal(
            Severity::Critical,
            Domain::Host,
            "space",
            "no free inodes on the state filesystem".to_owned(),
            "Dispatch pauses because no attempt can create its records. Collect retained \
             builds and probes."
                .to_owned(),
            Vec::new(),
        )];
    }
    if free < LOW_SPACE {
        return vec![signal(
            Severity::Critical,
            Domain::Host,
            "space",
            format!("{} free on the state filesystem", bytes(free)),
            format!(
                "Free space is under {}; dispatch pauses once it cannot reserve storage \
                 for the next attempts. Collect retained builds and probes.",
                bytes(LOW_SPACE)
            ),
            Vec::new(),
        )];
    }
    if context
        .history
        .last()
        .is_some_and(|sample| sample.observed_ms > snapshot.observed_ms)
    {
        return Vec::new();
    }
    let Some((elapsed, old_free)) = context.history.iter().rev().find_map(|sample| {
        let elapsed = snapshot.observed_ms.checked_sub(sample.observed_ms)?;
        (elapsed >= BASELINE_MS).then_some((elapsed, sample.free_bytes?))
    }) else {
        return Vec::new();
    };
    let used = old_free.saturating_sub(free);
    if used == 0 {
        return Vec::new();
    }
    let left_ms = u128::from(free) * u128::from(elapsed) / u128::from(used);
    let Ok(left_ms) = u64::try_from(left_ms) else {
        return Vec::new();
    };
    if left_ms > FILL_HORIZON_MS {
        return Vec::new();
    }
    vec![signal(
        Severity::Warning,
        Domain::Host,
        "space",
        format!("state filesystem fills in about {}", duration(left_ms)),
        format!(
            "{} free, {} less than in the sample of {} before. This holds if both were read on one \
             disk and its use goes on at that rate; the history names no disk.",
            bytes(free),
            bytes(used),
            duration(elapsed)
        ),
        Vec::new(),
    )]
}

fn throttling(context: &Context) -> Vec<Signal> {
    let mut profiles = BTreeSet::new();
    let mut attempts = 0;
    for job in &context.snapshot.jobs {
        for row in &job.attempts {
            let Some(kernel) = row.finished.as_ref().map(|finish| &finish.kernel) else {
                continue;
            };
            let (Some(usage), Some(throttled)) = (kernel.cpu_usage_usec, kernel.cpu_throttled_usec)
            else {
                continue;
            };
            if usage > 0 && throttled > usage / THROTTLE_RATIO {
                attempts += 1;
                profiles.insert(job.profile.as_str());
            }
        }
    }
    if attempts == 0 {
        return Vec::new();
    }
    vec![signal(
        Severity::Info,
        Domain::Host,
        "throttling",
        format!(
            "{attempts} attempt(s) throttled for over 1/{THROTTLE_RATIO} of their CPU usage time"
        ),
        format!(
            "Each slot's cpu.max quota throttles a multi-threaded worker; profiles {}",
            list(&profiles)
        ),
        Vec::new(),
    )]
}

fn probes(context: &Context) -> Vec<Signal> {
    let probes = context.snapshot.probes;
    if probes < MANY_PROBES {
        return Vec::new();
    }
    vec![signal(
        Severity::Info,
        Domain::Campaign,
        "probes",
        format!("{probes} admission probe directories retained"),
        "Each admit leaves one probe directory under probes/.".to_owned(),
        Vec::new(),
    )]
}

pub fn duration(ms: u64) -> String {
    let seconds = ms / 1000;
    match seconds {
        0..60 => format!("{}.{}s", seconds, (ms % 1000) / 100),
        60..3600 => format!("{}m{:02}s", seconds / 60, seconds % 60),
        3600..86_400 => format!("{}h{:02}m", seconds / 3600, (seconds % 3600) / 60),
        _ => format!("{}d{:02}h", seconds / 86_400, (seconds % 86_400) / 3600),
    }
}

pub fn bytes(value: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut scaled = value as f64;
    let mut unit = 0;
    while scaled >= 1024.0 && unit + 1 < UNITS.len() {
        scaled /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{value} B")
    } else {
        format!("{scaled:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
#[path = "signals_tests.rs"]
mod tests;
