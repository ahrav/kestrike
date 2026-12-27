//! Judges the alarm catalog over a fleet run's sealed reports and statuses. Each host agent seals its reports with
//! the production writer, and each reconciler actor seals the status part its `ZoneLoop` tick returns with a status
//! writer opened with that loop; [`AlarmLog`] keeps every sealed report and status in the order the fleet received
//! them, with the round's time as the receive clock. [`judged`] accepts each record with the production readers,
//! converts it to its contract view, evaluates every row of the catalog with the reference evaluator
//! (`failover::report::alarm_tests`) and compares the set of fired rows with the scenario's expected set.
//! [`refused_tags`] reads the zone loops' count of refused report tags from the sealed statuses, for the
//! forged-report witness of the host scenario's outcome.
//!
//! - SEALED-ONLY: each evaluated record passed a production reader. A status comes only from a reconciler actor's
//!   seal of its own tick's part, and a report only from a host agent's seal.
//! - EXACT-SET: a scenario with a stated set passes only when the set of fired row ids equals it, joined with the
//!   rows of [`IDLE`], which every judged run fires; otherwise it
//!   fails with [`ALARM_SET`], and the failure's detail lists the missing and the extra rows. The series a row fires
//!   on and the count of its firings are outside the comparison.
//! - CAUSED-ROW: if [`yielded`] returns true, the comparison permits [`CAUSED`] as an additional fired row.
//! - NO-CREDIT-WITHOUT-INPUT: a run with no sealed report, or with no sealed status while its reconcilers run,
//!   never passes. It reads `Unrun(NO_RECORDS)`, or fails `UNSEALED` where it has an expected set and a writer
//!   refused a seal for a reason other than its pacing. A scenario with no stated set reads `Unrun(NOT_JUDGED)`,
//!   and [`fleet_verdict`] reads it as incomplete evidence.
//!
//! The receive clock advances `ROUND_US` a round, so a row whose window counts microseconds (`status-absent` and
//! the two `*-unknown-rate` rows, 60 s and more) sees at most a few hundred milliseconds of a run.

use core::num::NonZeroU64;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::failover::records::Host;
use crate::failover::report::alarm_tests::{Deltas, Fired, Input, catalog, evaluate};
use crate::failover::report::status::{StatusReader, StatusWriter, ZonePart};
use crate::failover::report::{Reader, ReportKey, SealError};

use super::super::cycles::{Verdict, hex};
use super::hosts::{Scenario, host_key};

pub(crate) use super::hosts::SEALED_RECORDS as NO_RECORDS;
pub(crate) use super::oracles::{
    ALARM_INCOMPLETE as INCOMPLETE, ALARM_NOT_JUDGED as NOT_JUDGED, ALARM_PLANTED as PLANTED,
    ALARM_SET, ALARM_UNREAD as UNREAD, ALARM_UNSEALED as UNSEALED,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    Report,
    Status,
}

impl Source {
    /// The source name the catalog's rows use.
    fn name(self) -> &'static str {
        match self {
            Self::Report => "report",
            Self::Status => "status",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Sealed {
    pub(crate) at_us: u64,
    pub(crate) source: Source,
    pub(crate) bytes: Vec<u8>,
}

/// The sealed reports and statuses of a run in receive order, and two counts of the seals a writer refused: the
/// ticks a reconciler's status writer refused as early, and every other refused seal, of a tick's status part or of
/// a host's due report. The `Debug` form prints the counts and one SHA-256 over the records.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct AlarmLog {
    pub(crate) sealed: Vec<Sealed>,
    /// The ticks a status writer refused as early: a second tick of one loop inside its seal period. No scenario
    /// scripts one: each loop ticks once on a tick round, and the two-reconciler race actuates its second loop's
    /// tick of the round and takes no other. One fails the verdict of a run that [`verdict`] would pass.
    pub(crate) unsealed: u32,
    /// The ticks a status writer refused for any other reason and the due reports a host's writer refused, which
    /// fail the verdict of a run with an expected set, whatever records it holds: a refused seal adds no record.
    pub(crate) unsealable: u32,
    /// A test replaced the run's fault script, so its scenario's expected set does not apply.
    pub(crate) scripted: bool,
}

impl core::fmt::Debug for AlarmLog {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let count = |source| (self.sealed.iter()).filter(|s| s.source == source).count();
        f.debug_struct("AlarmLog")
            .field("reports", &count(Source::Report))
            .field("statuses", &count(Source::Status))
            .field("unsealed", &self.unsealed)
            .field("unsealable", &self.unsealable)
            .field("scripted", &self.scripted)
            .field("sha256", &hex(&self.digest()))
            .finish()
    }
}

impl AlarmLog {
    pub(crate) fn receive(&mut self, source: Source, at_us: u64, bytes: &[u8]) {
        self.sealed.push(Sealed {
            at_us,
            source,
            bytes: bytes.to_vec(),
        });
    }

    /// The SHA-256 over every record's receive time, source, length and bytes, in order.
    fn digest(&self) -> [u8; 32] {
        let mut hash = Sha256::new();
        for sealed in &self.sealed {
            hash.update(sealed.at_us.to_le_bytes());
            hash.update([sealed.source as u8]);
            hash.update((sealed.bytes.len() as u64).to_le_bytes());
            hash.update(&sealed.bytes);
        }
        hash.finalize().into()
    }

    fn holds(&self, source: Source) -> bool {
        self.sealed.iter().any(|sealed| sealed.source == source)
    }
}

fn reconciler(r: usize) -> Host {
    Host::new(0xD000 + r as u64).expect("a nonzero reconciler identity")
}

/// A loop's writer seals that loop's ticks under a boot nonce of its own, so a restarted loop's statuses form a new
/// boot whose sequences start at 1.
#[derive(Default)]
pub(crate) struct Sealers {
    writers: BTreeMap<usize, StatusWriter>,
    opened: BTreeMap<usize, u16>,
}

impl Sealers {
    /// Gives reconciler `r`'s new loop a writer that seals at most one status per `tick_us`.
    pub(crate) fn open(&mut self, r: usize, tick_us: u64) {
        let opened = self.opened.entry(r).or_default();
        *opened += 1;
        let mut boot = [0xD5; 16];
        boot[0] = r as u8;
        boot[1..3].copy_from_slice(&opened.to_le_bytes());
        let period = NonZeroU64::new(tick_us).expect("a nonzero tick period");
        let writer = crate::failover::report::status::tests::writer_of(reconciler(r), boot, period);
        self.writers.insert(r, writer);
    }

    /// Seals `part`, reconciler `r`'s tick at `now_us`, into `log` as received at `now_us`. A seal the writer
    /// refuses as early counts in [`AlarmLog::unsealed`], and any other refusal in [`AlarmLog::unsealable`].
    pub(crate) fn seal(&mut self, r: usize, part: &ZonePart, now_us: u64, log: &mut AlarmLog) {
        let writer = self
            .writers
            .get_mut(&r)
            .expect("a writer opened with the loop");
        match writer.seal(std::slice::from_ref(part), now_us, now_us) {
            Ok(bytes) => log.receive(Source::Status, now_us, &bytes),
            Err(SealError::Early) => log.unsealed += 1,
            Err(_) => log.unsealable += 1,
        }
    }
}

/// The contract views of the records the production readers accept from `log`, in receive order, and the count
/// they refused.
pub(crate) fn inputs(log: &AlarmLog) -> (Vec<Input>, u32) {
    use crate::failover::report::status::tests as status;
    let (mut reports, mut statuses) = (Reader::default(), StatusReader::default());
    let mut inputs = Vec::new();
    let mut refused = 0;
    for sealed in &log.sealed {
        let view = match sealed.source {
            Source::Report => {
                let key = |host: Host| Some(ReportKey::derive(&host_key(host)));
                let accepted = reports.accept(&sealed.bytes, key);
                accepted.map(|report| crate::failover::report::tests::view(&report))
            }
            Source::Status => {
                let accepted = statuses.accept(&sealed.bytes, status::key_of);
                accepted.map(|accepted| status::view(&accepted))
            }
        };
        match view {
            Ok(view) => inputs.push(Input::Record {
                at_us: sealed.at_us,
                source: sealed.source.name(),
                view,
            }),
            Err(_) => refused += 1,
        }
    }
    (inputs, refused)
}

/// The greatest count of host reports refused for their tag that a zone part of a sealed status of `log` carries,
/// over the statuses the production reader accepts in receive order; 0 when none carries one. A zone loop counts
/// the reports it refused since it started, by kind, in the part of each tick, and its actor seals that part, so
/// a count above 0 shows that a loop of the run refused a report's tag.
pub(crate) fn refused_tags(log: &AlarmLog) -> u32 {
    use crate::failover::report::status::{REFUSED, Refused, tests as status};
    let tag = (REFUSED.iter()).position(|kind| *kind == Refused::Tag);
    let tag = tag.expect("the table lists the tag label");
    let mut reader = StatusReader::default();
    let mut greatest = 0;
    for sealed in (log.sealed.iter()).filter(|sealed| sealed.source == Source::Status) {
        if let Ok(status) = reader.accept(&sealed.bytes, status::key_of) {
            let counts = status.zones.iter().map(|zone| zone.events.refused[tag]);
            greatest = counts.fold(greatest, u32::max);
        }
    }
    greatest
}

/// Every firing of every row of `catalog` over `inputs`, row by row in catalog order.
pub(crate) fn fired(catalog: &Value, inputs: &[Input]) -> Vec<Fired> {
    let rows = catalog["rows"].as_array().expect("the catalog's rows");
    (rows.iter())
        .flat_map(|row| evaluate(row, inputs, Deltas::ResetAware))
        .collect()
}

pub(crate) fn rows(fired: &[Fired]) -> BTreeSet<String> {
    fired.iter().map(|fired| fired.row.clone()).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Expected {
    /// The rows the scenario states. Its run is held to this set joined with the rows of [`IDLE`].
    Rows(&'static [&'static str]),
    /// The oracle holds no expected set for the run.
    NotJudged,
}

/// Judges `log` against `expected` under `catalog`: for a run with an expected set, `Fail(UNSEALED)` when a writer
/// refused a record for a reason other than its pacing, ahead of the record checks, since a run whose every seal of
/// a source was refused holds no record of it; `Unrun(NO_RECORDS)` when the run sealed no report, or no status
/// while `statuses` says its reconcilers run; `Unrun(NOT_JUDGED)` for a run with no expected set, whose records
/// and refused seals stay unread; `Fail(UNREAD)` when a reader refused a record; `Fail(ALARM_SET)` with every
/// missing and every extra row; `Pass`. The set a run is held to is `expected` joined with the rows of [`IDLE`].
/// A true [`yielded`] result also permits [`CAUSED`] as an additional fired row.
pub(crate) fn judged(
    log: &AlarmLog,
    catalog: &Value,
    expected: Expected,
    statuses: bool,
) -> Verdict {
    if matches!(expected, Expected::Rows(_)) && log.unsealable > 0 {
        return Verdict::Fail(UNSEALED, format!("{} refused seals", log.unsealable));
    }
    if !log.holds(Source::Report) || (statuses && !log.holds(Source::Status)) {
        return Verdict::Unrun(NO_RECORDS);
    }
    let Expected::Rows(expected) = expected else {
        return Verdict::Unrun(NOT_JUDGED);
    };
    let (inputs, refused) = inputs(log);
    if refused > 0 {
        return Verdict::Fail(UNREAD, format!("{refused} records"));
    }
    let fired = rows(&fired(catalog, &inputs));
    held(&fired, expected, yielded(&inputs))
}

/// `held` returns `Pass` when `fired` equals `expected` joined with the rows of [`IDLE`], and `Fail(ALARM_SET)`
/// with every missing and every extra row otherwise. A true `caused` admits [`CAUSED`] as an extra row.
pub(crate) fn held(fired: &BTreeSet<String>, expected: &[&str], caused: bool) -> Verdict {
    let expected: BTreeSet<String> = (expected.iter().chain(IDLE))
        .map(|row| (*row).to_owned())
        .collect();
    let missing: Vec<&String> = expected.difference(fired).collect();
    let extra: Vec<&String> = (fired.difference(&expected))
        .filter(|row| row.as_str() != CAUSED || !caused)
        .collect();
    if missing.is_empty() && extra.is_empty() {
        return Verdict::Pass;
    }
    Verdict::Fail(ALARM_SET, format!("missing {missing:?} extra {extra:?}"))
}

pub(crate) fn thinned(inputs: &[Input], phase: u64) -> Vec<Input> {
    let kept = |input: &&Input| match input {
        Input::Record {
            at_us,
            source: "status",
            ..
        } => (at_us / super::super::ROUND_US) % super::hosts::REPORT_ROUNDS == phase,
        _ => true,
    };
    inputs.iter().filter(kept).cloned().collect()
}

/// The row CAUSED-ROW admits beside a stated set.
pub(crate) const CAUSED: &str = "standby-silent";

/// `yielded` returns true when every status's total [`CAUSED`] blocker count is at most the shard count supported
/// by preceding reports. A host supports the shards its latest report names it standby of, in an entry of phase
/// `standby` and role `standby` with `named` true, when its latest `UNHEALTHY_REPORTS` reports carry one boot and
/// read `health` unhealthy.
pub(crate) fn yielded(inputs: &[Input]) -> bool {
    const UNHEALTHY_REPORTS: usize = 3;
    let mut seen: BTreeMap<u64, Vec<(Value, bool, u64)>> = BTreeMap::new();
    for input in inputs {
        let Input::Record { source, view, .. } = input else {
            continue;
        };
        if *source == Source::Report.name() {
            let waits = |entry: &&Value| {
                entry["phase"] == "standby" && entry["role"] == "standby" && entry["named"] == true
            };
            let entries = view["entries"].as_array();
            let named = entries.map_or(0, |entries| entries.iter().filter(waits).count());
            let unhealthy = view["health"] == "unhealthy";
            if let Some(host) = view["writer"]["host"].as_u64() {
                let report = (view["writer"]["boot"].clone(), unhealthy, named as u64);
                seen.entry(host).or_default().push(report);
            }
            continue;
        }
        let parts = view["zones"].as_array();
        let counts =
            (parts.into_iter().flatten()).filter_map(|part| part["blockers"][CAUSED].as_u64());
        let counted: u64 = counts.sum();
        let yields = |reports: &Vec<(Value, bool, u64)>| {
            let run = reports.len().checked_sub(UNHEALTHY_REPORTS)?;
            let (boot, _, named) = reports.last()?;
            let stands = reports[run..]
                .iter()
                .all(|(of, unhealthy, _)| of == boot && *unhealthy);
            stands.then_some(*named)
        };
        let caused: u64 = seen.values().filter_map(yields).sum();
        if counted > caused {
            return false;
        }
    }
    true
}

/// The run's alarm verdict: a planted run reads `Unrun(PLANTED)`, a run whose fault script a test replaced reads
/// as a run with no expected set, and every other run is [`judged`] under the shipped catalog against [`expected`],
/// with a status required when the scenario runs reconcilers. A run that would pass with an early tick refused
/// fails `UNSEALED`, whatever its scenario.
pub(crate) fn verdict(log: &AlarmLog, config: &super::Config) -> Verdict {
    static SHIPPED: std::sync::LazyLock<Value> = std::sync::LazyLock::new(catalog);
    if matches!(config.profile, super::Profile::Hostile(..)) {
        return Verdict::Unrun(PLANTED);
    }
    let expected = match log.scripted {
        true => Expected::NotJudged,
        false => expected(config),
    };
    let judged = judged(log, &SHIPPED, expected, config.scenario.repairs());
    match judged {
        Verdict::Pass if log.unsealed > 0 => {
            Verdict::Fail(UNSEALED, format!("{} early ticks", log.unsealed))
        }
        judged => judged,
    }
}

/// The fleet's alarm verdict over each scenario's verdict: the first failure; `Unrun(INCOMPLETE)` when any scenario
/// did not pass, a scenario with no expected set or no records included, or when no scenario was judged; `Pass`.
pub(crate) fn fleet_verdict(verdicts: &[Verdict]) -> Verdict {
    if let Some(failed) = verdicts.iter().find(|verdict| verdict.rule().is_some()) {
        return failed.clone();
    }
    match !verdicts.is_empty() && verdicts.iter().all(Verdict::passed) {
        true => Verdict::Pass,
        false => Verdict::Unrun(INCOMPLETE),
    }
}

/// The rows every judged run fires beside its scenario's stated set. The fleet's clients read each shard in a
/// burst and then leave it, so each judged scenario holds an owner whose served count stays flat for six reports
/// of one tenure behind a baseline report, and `owner-stalled`, which reads the count of completed reads and no
/// count of reads offered, fires on an owner that completes none, an idle one here, as it fires on a stalled one.
/// [`judged`] joins these rows to every stated set, so a judged run that does not fire one of them fails by
/// [`ALARM_SET`] with that row missing, as it does for any other row.
pub(crate) const IDLE: &[&str] = &["owner-stalled"];

const FENCED_SILENT: &[&str] = &["host-silent", "owner-attach-ended", "shard-silent"];
const FENCED_FRESH: &[&str] = &[
    "host-silent",
    "need-fresh",
    "owner-attach-ended",
    "shard-silent",
];
const LOST_SILENT: &[&str] = &[
    "hold-device",
    "producer-missing",
    "shard-silent",
    "volume-lost",
];
const LOST_OVERDUE: &[&str] = &[
    "fence-overdue",
    "hold-device",
    "owner-attach-ended",
    "volume-lost",
];
const ZONE_LOST: &[&str] = &[
    "fresh-held-zone-host",
    "host-silent",
    "need-fresh",
    "shard-silent",
];

/// The rows each scenario states for its run on its fixture shape, by the scenario and, for a one-zone settle, the
/// census cap of its shape; the run fires them and the rows of [`IDLE`]. A hostile store or registrant profile
/// admits its scenario's own episodes and changes no set.
/// The dependency-fault scenarios (a control-plane outage and a store window over a reconciler, a host, the serving
/// duties or an owner process), the successive-owner cells, the drawn cycles, the paused zone and the volume of an
/// earlier format have no expected set here. A one-zone repair scenario other than the settle, the full
/// census and the standby-target scenario has none under a census cap below its shard count, and the full census,
/// the standby-target scenario and every two-zone scenario whose reconcilers run have none under a cap other than
/// their fixture's. A scenario that runs no reconciler seals no status, so the census cap, which the status rows
/// alone read, has no bearing on its set.
///
/// The status rows fire only where reconciler actors run and seal a status, so a host scenario's lost host fires
/// none of them. An isolated owner's host, H0, counts its three unreachable probers' partitions suspect and reads
/// its own self-suspicion dwell (`self-suspect-host`).
///
/// A lost host reads silent on the zone's status (`host-silent`) and leaves its shards without a live owner while
/// the loss lasts (`shard-silent`); a shard whose owner and standby are both lost needs a fresh host (`need-fresh`);
/// three lost hosts of one zone bring every survivor to its self-suspicion threshold (`self-suspect-host` on the
/// survivors' reports, `self-suspect-zone` on the status). A census cap below the zone's
/// shard count raises `census-cap-below-shards` and, with the census listing every slot it holds, `census-near-cap`.
/// A shard that the full census leaves with no standby serves past the zone's standby target in the standby-target
/// scenario, which raises `no-standby-past-target` beside its census rows.
/// A standby-enrollment crash cell loses a standby's host alone (`host-silent`); a fresh-host cell loses owner and
/// standby. The slot-moved case reports `attach-closed`.
/// There the
/// slot's host and the named standby both hold an attach. The foreign registrant withdraws s0's owner, whose entry
/// reads the foreign registrant and the retirement request, and the status rows its shard blocked; a zone loss under
/// impaired evidence rows its shards blocked the same way. The regressed coverage read withdraws the faulted tenure
/// with its client's alarm clear (`withdrawn-regression`): each tenure's duties open a store client over an empty
/// watermark log, so the page's first version, whose fence is below the tenure's, passes the client and reaches the
/// fencing. A client that holds the tenure's fence as the page's mark refuses that read as its own regression, which
/// `store-regression` pages. The regressed shard-record read puts the store
/// regression watermark on the faulted tenure's entry, and its read under another namespace the store-instance
/// watermark (`store-instance-change`). A reconciler loop whose read of a shard record returns it under another
/// namespace, or below a version its client read, withdraws its store client, which its status names
/// (`store-instance-change-reconciler`, `store-regression-reconciler`).
///
/// The quorum loss ([`Scenario::QuorumLoss`]) loses H0 and H4 together (`host-silent`). While H4 is down, the
/// possible probers of H5, the standby of H0's shard s2, stand in one partition, fewer than any quorum counts, so the
/// zone's status names s2's blocker `QuorumUnreachable` (`quorum-unreachable`; QUORUM-PREMISE in
/// `failover::zone_loop::plan`), and s2 has no live owner until H4 returns and H5 takes it over (`shard-silent`).
///
/// A restart whose bump's reply is unknown holds, and its host's reports carry the held entry with that store outcome
/// (`unknown-recovery-write`). A lost volume reads lost on the zone's status (`volume-lost`), and its owner's
/// restart over the lost device holds at a device check, which the held entry carries (`hold-device`). The lost
/// volume's shard reads `Cold` while its replacement is pending or held, and `Silent` behind the flip to the
/// replacement until its owner's cold start reports. The flip waits for the lost volume's detach to settle, and the
/// length of that silent run follows where the flip's round lands in the hosts' report period: a scenario's set
/// holds `shard-silent` where the run reaches the row's window of six statuses, and lacks it where the run ends
/// under the window, as it does by one status where a replacement cell's crash follows the landed last write of
/// its step. A loss while another volume of
/// the zone reads impaired holds the replacement until the operator
/// releases it (`replacement-held`), with the shard blocked meanwhile (`shard-blocked`). A report that reaches the
/// zone loop with its tag altered counts as a refused tag on the zone's status (`report-forged`). A volume listed
/// attached to an instance no host runs makes its owner read its listing foreign (`enumeration-foreign`) and
/// withdraw with a flip request, and the shard blocked on it.
///
/// A takeover write restarts the loss fence's settle time and preserves the fence's start, so the flip lands
/// past the fence's bound (`fence-overdue`).
///
/// The attach-closed layout's three lost hosts and the zone scenarios' lost zone raise the zone host hold, which
/// stands while their shards' fresh-host needs wait (`fresh-held-zone-host`).
///
/// The scripted handoff ([`Scenario::Handoff`]) to a live, attached standby states no row. Its form whose target's
/// attach ended ([`Scenario::HandoffEnded`]) parks the
/// target, which publishes no status while it parks, so its host's reports list no entry for that process
/// (`producer-missing`); the zone loop counts the owner with no live attach lost and needs a fresh host
/// (`need-fresh`), and the shard stays silent until the designated host takes it over at the mark of the target's
/// ended attach (`shard-silent`). The record names the parked target owner while its attach entry is ended
/// (`owner-attach-ended`). The transfer runs while the loop's warm-up still holds the zone host hold over hosts it has
/// not yet read; `fresh-held-zone-host` takes warm-up as a hold guard, so the fresh need that waits there fires no
/// row of that hold.
///
/// A planned exit through the deploy gate ends the outgoing tenure through the owner's own drain, so its shard has
/// no live owner from that tenure's end until the next tenure serves, for longer than six statuses
/// (`shard-silent`): a deploy wave's restarts in place, whose restarted processes also publish no entry until they
/// run again (`producer-missing`), and the handoff through the gate ([`Scenario::PlannedHandoff`]). The fleet seals
/// five statuses per report period (`TICK_ROUNDS`, `REPORT_ROUNDS`). The one-host wave triggers `producer-missing`
/// on roots 1 to 3, and the planned handoff triggers it on root 1.
/// [`expected_thin`] gives the expected rows for the one-host wave and planned handoff at one status per report
/// period. In that
/// handoff's ended form ([`Scenario::PlannedHandoffEnded`]) the target parks (`producer-missing`,
/// `owner-attach-ended`, `shard-silent`) and the gate halts on the takeover that no transfer explains
/// (`wave-halted`); the loop designates the outgoing owner, which still holds its attach, within two statuses, short
/// of the three that `need-fresh` counts. The refused wave case's stalled restart holds its device (`hold-device`)
/// and halts the gate, and its host's restarted processes, whose loads read the root pair before their slots, run past
/// three of its reports with no entry (`producer-missing`).
pub(crate) fn expected(config: &super::Config) -> Expected {
    use super::hosts::WaveCase;
    use Scenario::*;
    let (root, cap) = (config.root, config.shape.cap);
    let cap_below = config.shape.zones == 1 && u32::from(cap) < config.shape.shards;
    let off_fixture = match config.scenario {
        CensusFull => cap != super::Config::census_full(root).shape.cap,
        PastTarget => cap != super::Config::past_target(root).shape.cap,
        Settle if config.shape.zones == 1 => false,
        scenario if config.shape.zones > 1 => {
            scenario.repairs() && cap != super::Config::az(root, scenario).shape.cap
        }
        scenario => cap_below && scenario.repairs(),
    };
    if off_fixture {
        return Expected::NotJudged;
    }
    let rows: &'static [&'static str] = match config.scenario {
        Impaired => &[
            "hold-device",
            "moved-unserved",
            "owner-attach-ended",
            "producer-missing",
            "shard-blocked",
        ],
        ImpairedBrief => &["hold-device", "shard-blocked"],
        Stall => &[
            "hold-device",
            "producer-missing",
            "shard-blocked",
            "shard-silent",
        ],
        SharedStall => &[
            "hold-device",
            "producer-missing",
            "shard-blocked",
            "shard-silent",
        ],
        LostAlone => LOST_SILENT,
        Replace(cell) => replace_rows(cell),
        Correlated | CorrelatedLate => &[
            "hold-device",
            "producer-missing",
            "replacement-held",
            "shard-blocked",
            "shard-silent",
            "volume-lost",
        ],
        DeposedCandidate => &[
            "attach-closed",
            "host-silent",
            "owner-attach-ended",
            "producer-missing",
            "shard-silent",
        ],
        PlannedHandoff if matches!(root, 2 | 3) => &["shard-silent"],
        Wave { .. } | WaveCase(WaveCase::Apart | WaveCase::Unenrolled | WaveCase::Retried) => {
            &["producer-missing", "shard-silent"]
        }
        WaveCase(WaveCase::Refused) => &[
            "hold-device",
            "moved-unserved",
            "owner-attach-ended",
            "producer-missing",
            "shard-blocked",
            "shard-silent",
            "wave-halted",
        ],
        PlannedHandoff => &["producer-missing", "shard-silent"],
        HandoffFault(fault) => handoff_fault_rows(fault),
        PlannedHandoffEnded => &[
            "moved-unserved",
            "owner-attach-ended",
            "producer-missing",
            "shard-silent",
            "wave-halted",
        ],
        HandoffWave { .. }
        | PlaneOutage
        | StoreOutage
        | StoreLatency
        | EnrollOutage
        | ServingOutage
        | ServingLatency
        | ServingUnknown
        | Restart(_)
        | Takeover(_)
        | Successive(_)
        | Cycles
        | ZonePaused
        | EarlierFormat { .. }
        | StandbyAcrossFlip
        | SupervisedKill
        | ImpairedReread
        | ColdFallback(_)
        | SingleLoss(_) => {
            return Expected::NotJudged;
        }
        Restarts | Reaches | HostLoss | PartitionLoss | FalseSuspicion | OwnerPause
        | StoreUnknown(_) => &[],
        PageRegressed => &["withdrawn-regression"],
        OwnerIsolation => &["self-suspect-host"],
        PartitionLossAt => &["self-suspect-host"],
        RecordRegressed => &["store-regression"],
        RecordNamespace => &["store-instance-change"],
        Settle if cap_below => &["census-cap-below-shards", "census-near-cap"],
        Settle => &[],
        StandbyLoss | StandbySilent => &["host-silent"],
        Reenroll => FENCED_SILENT,
        PartitionRepair => FENCED_SILENT,
        Racing => FENCED_SILENT,
        AttachSurvivor => FENCED_SILENT,
        DoubleLoss => FENCED_FRESH,
        QuorumLoss => &[
            "host-silent",
            "owner-attach-ended",
            "quorum-unreachable",
            "shard-silent",
        ],
        UnknownBump => &["producer-missing", "unknown-recovery-write"],
        HeldRing => &[
            "owner-attach-ended",
            "producer-missing",
            "shard-blocked",
            "shard-silent",
            CAUSED,
            "unknown-recovery-write",
        ],
        Forged => &["report-forged"],
        ReconcilerNamespace => &["store-instance-change-reconciler"],
        ReconcilerRegressed => &["store-regression-reconciler"],
        ForeignAttach => &[
            "enumeration-foreign",
            "retirement-requested",
            "shard-blocked",
        ],
        Crash(cell) if !cell.fresh => &["host-silent"],
        Crash(_) => FENCED_FRESH,
        PartitionRepairAt => &[
            "host-silent",
            "owner-attach-ended",
            "self-suspect-host",
            "self-suspect-zone",
            "shard-silent",
        ],
        CensusFull => &[
            "census-cap-below-shards",
            "census-near-cap",
            "census-refused-full",
            "host-silent",
            "need-fresh",
            "owner-attach-ended",
            "shard-silent",
        ],
        AttachClosed => &[
            "attach-closed",
            "fresh-held-zone-host",
            "host-silent",
            "need-fresh",
            "owner-attach-ended",
            "self-suspect-host",
            "self-suspect-zone",
            "shard-silent",
        ],
        Foreign => &[
            "registrant-foreign",
            "retirement-requested",
            "shard-blocked",
        ],
        SlotMoved => &[
            "attach-closed",
            "host-silent",
            "owner-attach-ended",
            "shard-silent",
        ],
        Handoff => &[],
        PastTarget => &[
            "census-cap-below-shards",
            "census-near-cap",
            "census-refused-full",
            "no-standby-past-target",
        ],
        HandoffEnded => &[
            "fence-overdue",
            "moved-unserved",
            "need-fresh",
            "owner-attach-ended",
            "producer-missing",
            "shard-silent",
        ],
        ZoneLoss => ZONE_LOST,
        ZoneDeposed => &[
            "fresh-held-zone-host",
            "host-silent",
            "need-fresh",
            "owner-attach-ended",
            "shard-silent",
        ],
        ZoneImpaired => &[
            "fresh-held-zone-host",
            "host-silent",
            "need-fresh",
            "shard-blocked",
            "shard-silent",
        ],
    };
    Expected::Rows(rows)
}

/// For the one-host wave and planned handoff on roots 1 to 3 at one status per report period, [`expected_thin`]
/// retains `producer-missing` when [`expected`] includes it and returns an empty row set otherwise.
pub(crate) fn expected_thin(config: &super::Config) -> Expected {
    let judged = matches!(
        config.scenario,
        Scenario::Wave { hosts: 1 } | Scenario::PlannedHandoff
    );
    match expected(config) {
        Expected::Rows(rows) if judged && (1..=3).contains(&config.root) => {
            match rows.contains(&"producer-missing") {
                true => Expected::Rows(&["producer-missing"]),
                false => Expected::Rows(&[]),
            }
        }
        _ => Expected::NotJudged,
    }
}

fn replace_rows(cell: super::volumes::ReplaceCell) -> &'static [&'static str] {
    use super::reconcile::Ending::{Acknowledged, Committed, Lost};
    use super::volumes::Boundary::{
        AddSpare, CreateCreated, CreateIssued, CreateOpen, Flip, RecordAttach, Replacement,
    };
    match (cell.boundary, cell.ending) {
        (CreateOpen | CreateIssued | CreateCreated | Replacement | RecordAttach | AddSpare, _)
        | (Flip, Lost) => LOST_SILENT,
        (Flip, Acknowledged | Committed) => &[
            "hold-device",
            "producer-missing",
            "volume-lost",
            "volume-unnamed",
        ],
    }
}

/// The alarm rows each planned handoff fault cell states for root 1, which its run fires beside the rows of
/// [`IDLE`]. A cell whose drain resumes H0's tenure in place
/// states no row: its controller abandons the handoff and the gate reads idle. Every cell past the withdrawal leaves
/// the shard with no live owner for longer than six statuses, between the outgoing tenure's end or crash and its
/// successor's service (`shard-silent`). The gate halts (`wave-halted`) in every cell that gives it no positive
/// evidence of the transfer: at its progress bound when the tenure's ledger refused the request, when the transfer
/// write was refused or lost, and when the outgoing process crashed, whose report never showed the exit withdrawn;
/// and on the takeover no transfer explains when the target dies, whose host's reports also stop (`host-silent`).
/// The transfer that commits with an unknown answer verifies and the gate reads idle. In the unread takeover the
/// outgoing host's reports stop, the loop's store reads fail through the scripted outage (`store-unread`), and the
/// gate halts on the takeovers of the outgoing host's shards: its two other shards', which no transfer explains,
/// and the handed shard's by the transfer's target, which the target's reported recovery kind names.
fn handoff_fault_rows(fault: super::handoff_faults::HandoffFault) -> &'static [&'static str] {
    use super::handoff_faults::{Boundary, HandoffFault};
    match fault {
        HandoffFault::Refused => &["wave-halted"],
        HandoffFault::StoreDown => &["store-unavailable-rate"],
        fault if fault.before() => &[],
        HandoffFault::TargetDies => &[
            "host-silent",
            "moved-unserved",
            "owner-attach-ended",
            "shard-silent",
            "wave-halted",
        ],
        HandoffFault::TransferUnknown => &["shard-silent"],
        HandoffFault::Crash(Boundary::Withdrawn | Boundary::TransferSent) => {
            &["producer-missing", "shard-silent", "wave-halted"]
        }
        HandoffFault::UnreadTakeover => &[
            "host-silent",
            "owner-attach-ended",
            "shard-silent",
            "store-unread",
            "wave-halted",
        ],
        _ => &["shard-silent", "wave-halted"],
    }
}
