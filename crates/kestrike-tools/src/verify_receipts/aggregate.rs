//! The aggregate verdict over the lane artifacts of one workflow run: for each lane the event
//! selects, the lane is complete where exactly one artifact holds a receipt of the expected
//! revision, run and attempt that completed, earns no refusal when credit judges its evidence
//! again, and covers the lane's committed domain.
//!
//! Each artifact is read, and each lane judged, by a bounded child through [`Children`]. The
//! reads and the judgments share [`AGGREGATE`] of wall time: each child runs for the smaller of
//! [`REJUDGE`]'s seconds and the time left, and an artifact or a lane reached after the time ran
//! out is refused by itself, so every lane still gets its entry.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::completion::Completion;
use super::credit::blocked_lines;
use super::domains::{Domain, LaneKey};
use super::fault::Fault;
use super::ingest::{Artifact, BARRIER_ARTIFACT, BARRIERS, Reading, codes_of};
use super::policy::{ADVISORY_JOBS, PENDING_JOBS};
use super::report::Refusal;
use super::shapes::{Expected, identity_gap};
use super::shared::{Crash, spelled};
use super::starts::{Limit, REJUDGE};
use super::values::{listed, said};
use crate::json::{Integer, Object, Text, Value};
use crate::text::text;
use crate::{ownership, python};

/// The wall time one aggregate spends reading artifacts and judging lanes. It leaves fifteen of
/// the `rust-gate` job's 25 minutes for the checkout, the download, the build of the tools and
/// the steps behind the aggregate.
pub const AGGREGATE: Duration = Duration::from_secs(600);

/// The bounded work of one aggregate: its clock, and the children that read one artifact and
/// judge one lane.
pub trait Children {
    /// The time on a monotonic clock since a fixed instant.
    fn elapsed(&mut self) -> Duration;

    /// `read` returns the document `ingest` gives for the artifact at `evidence` under
    /// `reading`, computed under `limit`.
    ///
    /// # Errors
    ///
    /// `read` returns a crash with the reason the child returned no document.
    fn read(&mut self, evidence: &Path, reading: Reading, limit: Limit) -> Result<Value, Crash>;

    /// On success, `judge` returns a list of refusal objects computed under `limit`.
    ///
    /// # Errors
    ///
    /// `judge` returns a crash with the reason the child returned no list.
    fn judge(&mut self, receipt: &Object, evidence: &Path, limit: Limit) -> Result<Value, Crash>;
}

/// One lane's line of the aggregate.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The job, with the module behind a blank where the lane has one.
    pub lane: Text,
    /// Why the lane is incomplete or pending, or `None` for a complete lane.
    pub reason: Option<Text>,
    /// The Quint records withheld at an external gate, for the Quint lane.
    pub blocked: Option<Object>,
    /// The lane's one receipt, where exactly one artifact holds a receipt for the lane.
    pub held: Option<Held>,
    /// The lane's incompleteness leaves the aggregate complete.
    pub advisory: bool,
    /// The lane's runner is not provisioned, and the lane earns no coverage credit.
    pub pending: bool,
}

/// The counts of a lane's one receipt and the artifact that holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    /// The receipt's `executions`, or null where it has none.
    pub executions: Value,
    /// The count of the receipt's executed names.
    pub executed: usize,
    pub artifact: Text,
}

impl Entry {
    /// `document` is the entry as the aggregate's report lists it.
    pub fn document(&self) -> Value {
        let mut entry = Object::new();
        entry.insert("lane", Value::String(self.lane.clone()));
        if self.pending {
            entry.insert("complete", Value::Bool(false));
            entry.insert("pending", Value::Bool(true));
            let reason = self.reason.clone().map_or(Value::Null, Value::String);
            entry.insert("reason", reason);
            return Value::Object(entry);
        }
        entry.insert("complete", Value::Bool(self.reason.is_none()));
        let reason = self.reason.clone().map_or(Value::Null, Value::String);
        entry.insert("reason", reason);
        if let Some(blocked) = &self.blocked {
            entry.insert("blocked", Value::Object(blocked.clone()));
        }
        if let Some(held) = &self.held {
            entry.insert("executions", held.executions.clone());
            entry.insert("executed", Value::Integer(Integer::from(held.executed)));
            entry.insert("artifact", Value::String(held.artifact.clone()));
        }
        if self.advisory {
            entry.insert("advisory", Value::Bool(true));
        }
        Value::Object(entry)
    }
}

/// The aggregate's verdict.
#[derive(Clone, Debug, PartialEq)]
pub struct Verdict {
    /// Every lane that is neither advisory nor pending is complete.
    pub complete: bool,
    /// One entry for each selected or found lane, and for an unselected barrier lane with an
    /// unread artifact, in the order of its job and module; then one for each pending job with
    /// no receipt and no such artifact.
    pub lanes: Vec<Entry>,
    /// Each artifact whose receipt is of another attempt, with that attempt, in the order of
    /// the artifacts' names.
    pub other: Vec<(Text, Text)>,
}

fn name_of(path: &Path) -> Text {
    Text::from_os(path.file_name().unwrap_or_default())
}

/// `artifacts` lists the directories directly below `lanes` in the order of their names by
/// code point, or nothing where `lanes` is no directory.
fn artifacts(lanes: &Path) -> Result<Vec<PathBuf>, Fault> {
    let lanes = spelled(lanes);
    if ownership::is_link(&lanes)? {
        let shown = Text::from_os(lanes.as_os_str()).repr();
        return Err(Fault::new(
            "Crash",
            text!("the lane collection ", shown, " is a symbolic link"),
        ));
    }
    if !ownership::is_dir(&lanes)? {
        return Ok(Vec::new());
    }
    let listing = std::fs::read_dir(&lanes).map_err(|error| Fault::system(&lanes, &error))?;
    let mut found = Vec::new();
    for entry in listing {
        let path = entry.map_err(|error| Fault::system(&lanes, &error))?.path();
        if ownership::is_dir(&path)? {
            found.push(path);
        }
    }
    found.sort_by_key(|path| name_of(path));
    Ok(found)
}

/// `limit_of` is the bound of a child with `left` of the aggregate's time: the smaller of
/// [`REJUDGE`]'s seconds and `left` in whole seconds, rounded up, or `None` where no time is
/// left.
fn limit_of(left: Duration) -> Option<Limit> {
    let seconds = left
        .as_secs()
        .saturating_add(u64::from(left.subsec_nanos() > 0));
    let seconds = seconds.min(u64::from(REJUDGE.seconds()));
    let seconds = NonZeroU32::new(u32::try_from(seconds).ok()?)?;
    Some(Limit::new(seconds, REJUDGE.bytes()))
}

/// `allowed` is a child's exact share of `left`, the aggregate's time left: the smaller of
/// [`REJUDGE`]'s seconds and `left`.
fn allowed(left: Duration) -> Duration {
    left.min(Duration::from_secs(u64::from(REJUDGE.seconds())))
}

/// A child's share of the aggregate's time, taken from one reading of the clock: the reading,
/// the child's bound and the time past the reading by which the child has ended.
struct Share {
    began: Duration,
    limit: Limit,
    allowed: Duration,
}

impl Share {
    /// `of` reads the clock once and returns the share of a child that starts now in an
    /// aggregate that ends at `ends`, or `None` where no time is left.
    fn of(children: &mut dyn Children, ends: Duration) -> Option<Self> {
        let began = children.elapsed();
        let left = ends.saturating_sub(began);
        Some(Self {
            began,
            limit: limit_of(left)?,
            allowed: allowed(left),
        })
    }

    /// `passed` holds where the clock now reads past the share's end.
    fn passed(&self, children: &mut dyn Children) -> bool {
        children.elapsed().saturating_sub(self.began) > self.allowed
    }
}

/// `late` is the reason of a child for `what` that ended past `allowed`, its share of the
/// aggregate's time, with the share in seconds rounded half to even.
fn late(what: &Text, allowed: Duration) -> Text {
    text!(
        what,
        " ran past ",
        format!("{:.0}", allowed.as_secs_f64()),
        " s"
    )
}

/// `ran_out` is the refusal's reason for work the aggregate reached with no time left.
fn ran_out(work: &str) -> Text {
    text!(
        "the aggregate's ",
        usize::try_from(AGGREGATE.as_secs()).unwrap_or(usize::MAX),
        " s ran out before ",
        work
    )
}

/// `ci_member` returns the member `name` of the receipt's `ci`, or null where the receipt has
/// no `ci` object or the object lacks the member.
fn ci_member<'a>(receipt: &'a Object, name: &str) -> &'a Value {
    match receipt.get("ci") {
        Some(Value::Object(ci)) => ci.get(name).unwrap_or(&Value::Null),
        _ => &Value::Null,
    }
}

/// One artifact's receipt for a lane: its directory, the receipt, the codes of its refusals,
/// or `None` for a receipt that credit has yet to judge, and the mark the aggregate sent for
/// the read that gave the receipt, the `judge` of its [`Reading`]. The mark records what the
/// aggregate asked of that read and is no proof that the child ran the scan's judgment. An
/// empty list of those codes is taken for a judgment only from a read sent with the mark set.
type Found = (PathBuf, Object, Option<Vec<Text>>, bool);

/// `uncovered` returns why `receipt` leaves its lane's `domain` uncovered: no execution, other
/// executed names than the domain's, or another execution count than the declared one.
fn uncovered(receipt: &Object, domain: &Domain) -> Option<Text> {
    let executions = receipt.get("executions").unwrap_or(&Value::Null);
    if !python::truthy(executions) {
        return Some(Text::from("zero executions"));
    }
    let executed: BTreeSet<Text> = match receipt.get("executed") {
        Some(Value::Array(names)) => names
            .iter()
            .filter_map(|name| match name {
                Value::String(name) => Some(name.clone()),
                _ => None,
            })
            .collect(),
        _ => BTreeSet::new(),
    };
    if let Some(names) = &domain.names
        && executed != *names
    {
        return Some(text!(
            "executed ",
            executed.len(),
            " names, missing ",
            listed(names.difference(&executed).take(5)),
            ", outside the domain ",
            listed(executed.difference(names).take(5))
        ));
    }
    let count = domain.count.as_ref()?;
    (!python::equal(executions, &Value::Integer(count.clone())))
        .then(|| text!(said(executions), " executions, declared ", count))
}

/// `aggregate` judges the lane artifacts below `lanes` against `domains`, the lanes `event`
/// selects, and `expected`, the revision, run and attempt of the workflow run.
///
/// An artifact is a directory directly below `lanes`; they are read in the order of their
/// names. Where `domains` selects the barrier lane, an artifact the first read answers as that
/// lane's scan is read once more, with the judgment, behind every other artifact. A scan that
/// any other read answers, one under an unselected barrier lane or one of the second read, is
/// no document: the artifact is refused and marked as the barrier lane's. An artifact the
/// read refuses, and one with no receipt, is kept by name for its lane's reason. A receipt of
/// another attempt than the expected one is listed in `other` and left out. A receipt whose
/// artifact's name does not end in `-<run>-<attempt>` of its own `ci` carries the refusal
/// `identity`, and credit does not judge it again.
///
/// A lane is incomplete for the first of: a receipt no domain selects; no receipt, with the
/// first refused artifact or the first receiptless artifact whose name opens with the lane's
/// prefix; more than one receipt; a receipt that fails [`identity_gap`]; a completion other
/// than `completed`; a refusal, of the artifact's own or of the lane's second judgment; and a
/// receipt that leaves the domain uncovered. The artifact's own refusals are the list its read
/// gave and the `identity` its name earned. Where it has either, they are the lane's judgment
/// and no second judgment starts; where it has neither, the second judgment starts. An empty
/// list with no `identity` is taken for a judgment only from a read sent with the mark `judge`
/// set, the second read of a selected barrier lane's scan, and for the barrier lane alone:
/// from any other read, and for every other lane, it is the lane's own `unbound-input`, the
/// code of a second judgment that returned no list, and no second judgment starts. The mark
/// is what the aggregate asked of the read: it does not show that the child ran the scan's
/// judgment. `blocks` returns the Quint records withheld at an external gate, which the Quint
/// lane's entry lists. A pending job with no receipt gets one more entry.
///
/// Where `domains` leaves the barrier lane out, a refused artifact is that lane's where the
/// read marked it, where it answered a scan, or where its name opens with
/// `evidence-barriers-`, and it is no other lane's, whatever lane's prefix its name opens with.
/// A selected lane with no receipt and no artifact of its own, but with such an artifact by its
/// prefix, has no receipt attributable to it: the aggregate does not know whether that lane ran.
/// With such an artifact and no receipt for the lane, the lane
/// `barriers` is incomplete with the first such artifact and its refusal. With such an
/// artifact the job `barriers` gets no pending entry, so an unread barrier artifact never
/// reads as a lane that did not run.
///
/// # Errors
///
/// `aggregate` returns a `ValueError` fault for an expected revision, run or attempt that is
/// false by Python's truth, a `Crash` fault for a `lanes` that is a symbolic link, a system
/// fault where `lanes` cannot be listed, the crash of [`identity_gap`] and the fault of
/// `blocks`. It returns the crash of an artifact's read, and the fault of [`rejudged`] for a
/// lane's second judgment, where that crash is one of [`Crash::found_no_room`]: a refused
/// reservation, a child's or this process's over a child's document, ends the aggregate, and
/// is neither an artifact left unread nor a lane refused under `unbound-input`.
///
/// An advisory lane keeps its own entry: behind an artifact of a selected lane of
/// [`ADVISORY_JOBS`], which [`artifact_prefix`] tells by the artifact's name, and behind that
/// lane's second judgment, such a crash is taken as every other crash is. The artifact is left
/// unread in the crash's words or the lane reads `unbound-input`, and the aggregate goes on,
/// since the lane's entry never makes the aggregate incomplete.
pub fn aggregate(
    lanes: &Path,
    event: &str,
    expected: Expected<'_>,
    domains: &BTreeMap<LaneKey, Domain>,
    blocks: &dyn Fn() -> Result<Object, Fault>,
    children: &mut dyn Children,
) -> Result<Verdict, Fault> {
    let wanted = [
        ("revision", expected.revision),
        ("run", expected.run),
        ("attempt", expected.attempt),
    ];
    if !wanted.iter().all(|(_, value)| python::truthy(value)) {
        let mut shown = Object::new();
        for (name, value) in wanted {
            shown.insert(name, value.clone());
        }
        return Err(Fault::new(
            "ValueError",
            text!(
                "the aggregate needs a nonempty expected revision, run and attempt: ",
                python::repr_3_9(&Value::Object(shown))
            ),
        ));
    }
    let ends = children.elapsed().saturating_add(AGGREGATE);
    let barriers: LaneKey = (Text::from(BARRIERS), None);
    let selected = domains.contains_key(&barriers);
    let mut found: BTreeMap<LaneKey, Vec<Found>> = BTreeMap::new();
    let (mut other, mut unread) = (Vec::new(), Vec::new());
    let mut refused: Vec<(Text, Text)> = Vec::new();
    let mut marked: BTreeSet<Text> = BTreeSet::new();
    let mut queue: VecDeque<(PathBuf, bool)> = artifacts(lanes)?
        .into_iter()
        .map(|evidence| (evidence, false))
        .collect();
    while let Some((evidence, judge)) = queue.pop_front() {
        let name = name_of(&evidence);
        let Some(share) = Share::of(children, ends) else {
            refused.push((name, ran_out("the artifact was read")));
            continue;
        };
        let what = text!("reading ", name);
        let reading = Reading { selected, judge };
        let advisory = domains.keys().any(|(job, module)| {
            advisory_job(job) && name.starts_with(&artifact_prefix(job, module.as_ref()))
        });
        let read = match children.read(&evidence, reading, share.limit) {
            Err(crash) if crash.found_no_room() && !advisory => return Err(crash.into()),
            _ if share.passed(children) => Artifact::unmarked(late(&what, share.allowed)),
            Ok(document) => Artifact::of(&what, document),
            Err(crash) => Artifact::unmarked(crash.sentence().clone()),
        };
        let (receipt, mut codes) = match read {
            Artifact::Scan if selected && !judge => {
                queue.push_back((evidence, true));
                continue;
            }
            // A scan is the first reply for a selected barrier lane's artifact alone. Under an
            // unselected lane, and from the read asked to judge, a `scan` is no document; the
            // reply names the artifact as the barrier lane's, so it is refused under the mark.
            Artifact::Scan => {
                marked.insert(name.clone());
                refused.push((name, text!(what, " returned no artifact document")));
                continue;
            }
            Artifact::Refused { reason, barrier } => {
                if barrier {
                    marked.insert(name.clone());
                }
                refused.push((name, reason));
                continue;
            }
            Artifact::Unread => {
                unread.push(name);
                continue;
            }
            Artifact::Receipt { receipt, codes } => (receipt, codes),
        };
        let ran = ci_member(&receipt, "GITHUB_RUN_ATTEMPT").clone();
        if !matches!(ran, Value::Null) && said(&ran) != said(expected.attempt) {
            other.push((name, said(&ran)));
            continue;
        }
        let suffix = text!(
            "-",
            said(ci_member(&receipt, "GITHUB_RUN_ID")),
            "-",
            said(&ran)
        );
        if !name.ends_with(&suffix) {
            codes.get_or_insert_with(Vec::new).push("identity".into());
        }
        let Some(Value::String(job)) = receipt.get("job") else {
            unreachable!("`Artifact::of` returns a receipt whose job is a text");
        };
        let module = match receipt.get("module") {
            Some(Value::String(module)) => Some(module.clone()),
            _ => None,
        };
        let key = (job.clone(), module);
        found
            .entry(key)
            .or_default()
            .push((evidence, receipt, codes, judge));
    }
    // Every second read follows the first reads, so the list takes the order of the
    // artifacts' names here.
    other.sort_by(|left: &(Text, Text), right| left.0.cmp(&right.0));
    let prefix = Text::from(BARRIER_ARTIFACT);
    let barred = refused
        .iter()
        .find(|(name, _)| !selected && (marked.contains(name) || name.starts_with(&prefix)));
    let keys: BTreeSet<&LaneKey> = domains
        .keys()
        .chain(found.keys())
        .chain(barred.map(|_| &barriers))
        .collect();
    let mut verdict = Verdict {
        complete: true,
        lanes: Vec::new(),
        other,
    };
    for key in keys {
        let (job, module) = key;
        let lane = match module.as_ref().filter(|module| !module.is_empty()) {
            Some(module) => text!(job, " ", module),
            None => job.clone(),
        };
        let entries = found.get(key).map_or(&[][..], Vec::as_slice);
        let domain = domains.get(key);
        let advisory = domain.is_some() && advisory_job(job);
        let reason = match (domain, entries) {
            (None, []) => {
                let Some((artifact, refusal)) = barred else {
                    unreachable!("an unselected lane with no receipt is the barred barrier lane");
                };
                Some(text!(
                    "an artifact for ",
                    lane,
                    ", which the ",
                    event,
                    " event does not select, is left unread: ",
                    artifact,
                    ": ",
                    refusal
                ))
            }
            (None, _) => Some(text!(
                "a receipt for ",
                lane,
                ", which the ",
                event,
                " event does not select"
            )),
            (Some(_), []) => {
                let prefix = artifact_prefix(job, module.as_ref());
                let mut named = refused.iter().filter(|(name, _)| name.starts_with(&prefix));
                let given = named.clone().next().is_some();
                let unsafe_tree = named.find(|(name, _)| selected || !marked.contains(name));
                let held = unread.iter().find(|name| name.starts_with(&prefix));
                Some(match (unsafe_tree, held) {
                    (Some((name, reason)), _) => {
                        text!("the lane's artifact ", name, " is left unread: ", reason)
                    }
                    (None, Some(name)) => {
                        text!("the lane ran, and its artifact ", name, " holds no receipt")
                    }
                    // The mark says whose the refusal is and not whether this lane ran.
                    (None, None) if given => Text::from(
                        "no receipt attributable to this lane: a refused artifact under its name is given to barriers",
                    ),
                    (None, None) => Text::from(
                        "no receipt: the lane did not run (an unavailable runner, a skipped prerequisite or a missing artifact)",
                    ),
                })
            }
            (Some(domain), [(evidence, receipt, codes, judged)]) => {
                let completion = receipt.get("completion").unwrap_or(&Value::Null);
                let completed = Value::String(Completion::Completed.word().into());
                if let Some(gap) = identity_gap(receipt, expected)? {
                    Some(Text::from(gap))
                } else if !python::equal(completion, &completed) {
                    Some(text!("completion ", said(completion)))
                } else {
                    // A lane is complete only behind a judgment, and the aggregate asks a read
                    // to judge for the barrier lane's scan alone: the empty list of a read's
                    // document is taken for a judgment only from a read sent with the mark set,
                    // which `judged` holds, and only under the barrier lane's key.
                    let scanned = *judged && *key == barriers;
                    let codes = match codes {
                        Some(codes) if codes.is_empty() && !scanned => unbound(),
                        Some(codes) => codes.clone(),
                        None => rejudged(children, ends, receipt, evidence, advisory)?,
                    };
                    if codes.is_empty() {
                        uncovered(receipt, domain)
                    } else {
                        let codes: BTreeSet<&Text> = codes.iter().collect();
                        Some(text!("credit refused: ", listed(codes)))
                    }
                }
            }
            (Some(_), entries) => {
                let names: Vec<Text> = entries.iter().map(|entry| name_of(&entry.0)).collect();
                Some(text!(entries.len(), " receipts: ", listed(&names)))
            }
        };
        let held = match entries {
            [(evidence, receipt, _, _)] => Some(Held {
                executions: receipt.get("executions").cloned().unwrap_or(Value::Null),
                executed: receipt
                    .get("executed")
                    .and_then(python::len)
                    .unwrap_or_default(),
                artifact: name_of(evidence),
            }),
            _ => None,
        };
        verdict.complete &= reason.is_none() || advisory;
        verdict.lanes.push(Entry {
            lane,
            reason,
            blocked: if *job == "quint" {
                Some(blocks()?)
            } else {
                None
            },
            held,
            advisory,
            pending: false,
        });
    }
    for (job, reason) in PENDING_JOBS {
        let unread = *job == BARRIERS && barred.is_some();
        if !unread && !found.keys().any(|(found, _)| found == job) {
            verdict.lanes.push(Entry {
                lane: Text::from(*job),
                reason: Some(Text::from(*reason)),
                blocked: None,
                held: None,
                advisory: false,
                pending: true,
            });
        }
    }
    Ok(verdict)
}

/// `unbound` is the codes of a lane for which the aggregate takes no judgment's list of
/// refusals: the lane's own `unbound-input`, alone.
fn unbound() -> Vec<Text> {
    vec![Text::from("unbound-input")]
}

/// `advisory_job` holds for a job of [`ADVISORY_JOBS`], whose lane is advisory where the
/// event selects it.
fn advisory_job(job: &Text) -> bool {
    job.to_str().is_some_and(|job| ADVISORY_JOBS.contains(&job))
}

/// `artifact_prefix` is what the name of an artifact of the lane `job` and `module` opens
/// with: `evidence-loom-<module>-` for a Loom lane and `evidence-<job>-` for every other. It
/// is how the aggregate tells whose an artifact is that gave no receipt.
fn artifact_prefix(job: &Text, module: Option<&Text>) -> Text {
    if *job == "loom" {
        let module = module.cloned().unwrap_or_else(|| Text::from("None"));
        text!("evidence-loom-", module, "-")
    } else {
        text!("evidence-", job, "-")
    }
}

/// `rejudged` returns the codes of the refusals the lane's second judgment gives, from a child
/// bounded by the aggregate's time left. A judgment that returns no list of refusals, and one
/// reached with no time left, gives the lane's own `unbound-input`.
///
/// # Errors
///
/// `rejudged` returns the fault of a judgment whose crash is one of
/// [`Crash::found_no_room`], whenever the child ended: a refused reservation, the child's or
/// this process's over the child's document, says nothing of the lane's evidence, so it is no
/// refusal of the lane. For an `advisory` lane it returns no such fault: the judgment gave no
/// list of refusals, as for every other crash.
fn rejudged(
    children: &mut dyn Children,
    ends: Duration,
    receipt: &Object,
    evidence: &Path,
    advisory: bool,
) -> Result<Vec<Text>, Fault> {
    let Some(share) = Share::of(children, ends) else {
        return Ok(unbound());
    };
    let judged = match children.judge(receipt, evidence, share.limit) {
        Err(crash) if crash.found_no_room() && !advisory => return Err(crash.into()),
        judged => judged,
    };
    if share.passed(children) {
        return Ok(unbound());
    }
    let codes = judged.ok().and_then(|refusals| codes_of(&refusals));
    Ok(codes.unwrap_or_else(unbound))
}

/// What the `aggregate` command reports for a [`Verdict`].
pub struct Report {
    /// The lines of the run's summary: the heading, one line for each lane with the lines of
    /// its withheld Quint cases, and one line for each receipt of another attempt.
    pub lines: Vec<Text>,
    /// One `incomplete` refusal for each incomplete lane that is neither advisory nor pending.
    pub refusals: Vec<Refusal>,
    /// The report's members beside its verdict: `lanes`, `other_attempts` and `event`.
    pub extra: Object,
}

impl Verdict {
    /// `report` writes a complete lane as its execution count, its count of executed names and
    /// its artifact, and every other lane with its reason.
    ///
    /// # Errors
    ///
    /// `report` returns the fault of [`blocked_lines`] for the Quint lane's withheld records.
    pub fn report(&self, event: &str) -> Result<Report, Fault> {
        let state = if self.complete {
            "complete"
        } else {
            "incomplete"
        };
        let mut lines = vec![text!("### Rust gate evidence: ", state, " (", event, ")")];
        let mut refusals = Vec::new();
        for entry in &self.lanes {
            let reason = entry.reason.clone().unwrap_or_default();
            let line = match (&entry.reason, &entry.held) {
                (None, Some(held)) => text!(
                    "- ",
                    entry.lane,
                    ": ",
                    said(&held.executions),
                    " executions over ",
                    held.executed,
                    " names, `",
                    held.artifact,
                    "`"
                ),
                _ if entry.pending => {
                    text!("- ", entry.lane, ": pending, no coverage credit, ", reason)
                }
                _ if entry.advisory => {
                    text!("- ", entry.lane, ": advisory, incomplete, ", reason)
                }
                _ => text!("- ", entry.lane, ": incomplete, ", reason),
            };
            lines.push(line);
            if let Some(blocked) = &entry.blocked {
                lines.extend(blocked_lines(blocked)?);
            }
            if entry.reason.is_some() && !entry.advisory && !entry.pending {
                refusals.push(Refusal {
                    code: "incomplete",
                    record: Value::String(entry.lane.clone()),
                    reason,
                });
            }
        }
        let mut others = Vec::new();
        for (lane, attempt) in &self.other {
            lines.push(text!(
                "- `",
                lane,
                "`: attempt ",
                attempt,
                ", kept and not read"
            ));
            let mut other = Object::new();
            other.insert("lane", Value::String(lane.clone()));
            other.insert("attempt", Value::String(attempt.clone()));
            others.push(Value::Object(other));
        }
        let mut extra = Object::new();
        extra.insert(
            "lanes",
            Value::Array(self.lanes.iter().map(Entry::document).collect()),
        );
        extra.insert("other_attempts", Value::Array(others));
        extra.insert("event", Value::String(event.into()));
        Ok(Report {
            lines,
            refusals,
            extra,
        })
    }
}

#[cfg(test)]
#[path = "aggregate_tests.rs"]
mod tests;
