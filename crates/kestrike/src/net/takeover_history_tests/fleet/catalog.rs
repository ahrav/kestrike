//! The fleet's scenario catalog: one [`Entry`] for each scenario [`catalog`] names and for each cell of the crash,
//! replacement, unknown-reply, restart, takeover and successive-owner cell tables, with the outcome its runs must end
//! in, and the sweeps over it. The list is kept by hand: [`every_scenario`] sweeps it, and [`root_digests`] passes it
//! to [`digests`]. The deploy waves and their cases, the planned handoffs and their fault cells, `UnknownBump`,
//! `Forged`, `ForeignAttach`, `RecordNamespace`, `SharedStall`, `EarlierFormat`, `DeposedCandidate` and the two
//! reconciler-read scenarios run on their own tests. The drawn cycles of `Config::large` are scheduled apart:
//! [`root_digests`] ends with their digest line ([`cycles_digest`]), and `cycles::discovery` runs their roots.
//!
//! `Report::hosted_credit` returns the first failed verdict of `Report::failures` before calling
//! `hosts::expected`, so for hosted scenarios [`Entry::met`] requires `hosts::expected(report).passed()` in addition
//! to the matching credit for `Required::Hostile` and `Required::Fails`. A `Required::Fails` whose rule the
//! scenario's own outcome judges is met when `hosts::expected(report)` returns that failure. The credit names one
//! failed verdict, so a `Required::Fails` also requires that every verdict of `Report::failures` fails by its rule:
//! a run that breaks a second rule beside the required one does not end in the required outcome. A failed credit
//! also reads no verdict behind the failures, so a `Required::Fails` requires that none of those the credit of the
//! run without its failures would read is `Unrun` or `Inconclusive` (`Entry::open`).

use std::collections::BTreeMap;

use super::super::cycles::Verdict;
use super::hosts::{self, Unknown};
use super::reconcile::CrashCell;
use super::volumes::ReplaceCell;
use super::{Config, HOSTILE, Profile, Report, Stopped, replay, restarting, run, successive};

/// The outcome a catalog entry's runs must end in: credit pass, a hostile profile's unrun credit with every
/// witness reached, or the failure of the named rule. An entry requires `Pass` exactly when its profile is legal:
/// [`swept`] counts a run as legal by this outcome and the `fleet-scenarios` row's judge by the profile its line
/// names, and the two counts agree only under that pairing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Required {
    Pass,
    Hostile,
    Fails(&'static str),
}

/// One scenario or cell of the catalog: its name, its configuration on root 1 and its required outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) name: String,
    pub(crate) config: Config,
    pub(crate) required: Required,
}

impl Entry {
    /// The entry of `config` under `name`, requiring credit pass of a legal profile and the hostile outcome of any
    /// other.
    pub(crate) fn new(name: impl Into<String>, config: Config) -> Self {
        let required = match config.profile {
            Profile::Legal => Required::Pass,
            Profile::Hostile(..) | Profile::Arm(_) => Required::Hostile,
        };
        Self {
            name: name.into(),
            config,
            required,
        }
    }

    pub(crate) fn on(&self, root: u64) -> Config {
        Config {
            root,
            ..self.config
        }
    }

    /// Whether `report` ends in the entry's required outcome. For a hosted scenario, a hostile entry and a required
    /// failure also require `hosts::expected(report)` to pass, except that `Required::Fails(rule)` also accepts a
    /// failure with the same `rule`. A required failure is all the run falls short by: every failed verdict the
    /// credit reads (`Report::failures`) carries `rule`, and no verdict the credit would read behind them is open
    /// (`Entry::open`).
    pub(crate) fn met(&self, report: &Report) -> bool {
        let credit = report.credit();
        let reached = || !report.config.scenario.hosted() || hosts::expected(report).passed();
        match self.required {
            Required::Pass => credit == Verdict::Pass,
            Required::Hostile => reached() && credit == Verdict::Unrun(HOSTILE),
            Required::Fails(rule) => {
                let outcome = || hosts::expected(report).rule() == Some(rule);
                let alone = Self::other_failure(report, rule).is_none();
                let decided = Self::open(report).is_none();
                (reached() || outcome()) && credit.rule() == Some(rule) && alone && decided
            }
        }
    }

    /// The first failed verdict the credit of `report` reads that fails by another rule than `rule`.
    fn other_failure<'a>(report: &'a Report, rule: &str) -> Option<&'a Verdict> {
        report.failures().find(|failed| failed.rule() != Some(rule))
    }

    /// The first `Unrun` or `Inconclusive` verdict among those the credit of `report` reads once no verdict fails:
    /// every named verdict of a run with no hosts, and of a host scenario's run those its scenario judges
    /// (`Scenario::judges`).
    fn open(report: &Report) -> Option<&Verdict> {
        let scenario = report.config.scenario;
        let read = |name: &str| !scenario.hosted() || scenario.judges(name);
        let undecided =
            |verdict: &Verdict| matches!(verdict, Verdict::Unrun(_) | Verdict::Inconclusive(_));
        let mut named = report.verdicts.named().into_iter();
        named.find_map(|(name, verdict)| (read(name) && undecided(verdict)).then_some(verdict))
    }

    /// Credits one run of the entry: `report` meets the required outcome and `replayed`, the replay of its recording,
    /// is an equal report.
    ///
    /// # Errors
    ///
    /// `replayed to` and the replay's result when it stopped or differs, and otherwise the credit of a report that
    /// misses the required outcome. Neither names the entry or the root, which each caller puts ahead of the reason. A
    /// report whose credit is the failure the entry requires misses the outcome by a failed verdict of another rule,
    /// by an open verdict (`Entry::open`), or by its host verdict: a missing witness or an outcome that fails by
    /// another rule ([`Entry::met`]). The error is that failed verdict, with none of another rule the open verdict,
    /// and with none open the host verdict.
    pub(crate) fn credited(
        &self,
        report: &Report,
        replayed: &Result<Report, Stopped>,
    ) -> Result<(), String> {
        if replayed.as_ref() != Ok(report) {
            return Err(format!("replayed to {replayed:?}"));
        }
        if self.met(report) {
            return Ok(());
        }
        let credit = report.credit();
        match self.required {
            Required::Fails(rule) if credit.rule() == Some(rule) => {
                let other = Self::other_failure(report, rule).or_else(|| Self::open(report));
                Err(other.map_or_else(|| hosts::expected(report).word(), Verdict::word))
            }
            _ => Err(credit.word()),
        }
    }
}

/// The catalog's entries: one for each scenario it names and one for each cell of the crash, replacement,
/// unknown-reply, restart, takeover and successive-owner cell tables.
pub(crate) fn catalog() -> Vec<Entry> {
    let mut entries = vec![
        Entry::new("restarts-six", Config::six(1)),
        Entry::new("restarts-dense", Config::dense(1)),
        Entry::new("settle", Config::settle(1)),
        Entry::new("tiny-settle", Config::tiny_settle(1)),
        Entry::new("az-settle", Config::az_settle(1)),
        Entry::new("host-loss", Config::host_loss(1)),
        Entry::new("host-loss-limited-share", Config::limited(1)),
        Entry::new("partition-loss", Config::partition_loss(1)),
        Entry::new("partition-loss-at-threshold", Config::partition_loss_at(1)),
        Entry::new("false-suspicion", Config::false_suspicion(1)),
        Entry::new("owner-pause", Config::owner_pause(1)),
        Entry::new("owner-isolation", Config::owner_isolation(1)),
        Entry::new("supervised-kill", Config::supervised_kill(1)),
        Entry::new("reenroll", Config::reenroll(1)),
        Entry::new("slot-moved", Config::slot_moved(1)),
        Entry::new("standby-loss", Config::standby_loss(1)),
        Entry::new("standby-silent", Config::standby_silent(1)),
        Entry::new("held-ring", Config::held_ring(1)),
        Entry::new("double-loss", Config::double_loss(1)),
        Entry::new("partition-repair", Config::partition_repair(1)),
        Entry::new(
            "partition-repair-at-threshold",
            Config::partition_repair_at(1),
        ),
        Entry::new("census-full", Config::census_full(1)),
        Entry::new("attach-survivor", Config::attach_survivor(1)),
        Entry::new("attach-closed", Config::attach_closed(1)),
        Entry {
            required: Required::Fails(super::oracles::FLIP_REQUEST),
            ..Entry::new("foreign", Config::foreign(1))
        },
        Entry::new("racing", Config::racing(1)),
        Entry::new("impaired", Config::impaired(1)),
        Entry::new("impaired-brief", Config::impaired_brief(1)),
        Entry::new("impaired-reread", Config::impaired_reread(1)),
        Entry::new("stall", Config::stall(1)),
        Entry::new("lost-alone", Config::lost_alone(1)),
        Entry::new("correlated", Config::correlated(1)),
        Entry::new("correlated-late", Config::correlated_late(1)),
        Entry::new("zone-loss", Config::zone_loss(1)),
        Entry::new("zone-impaired", Config::zone_impaired(1)),
        Entry::new("zone-deposed", Config::zone_deposed(1)),
        Entry::new("zone-paused", Config::zone_paused(1)),
        Entry::new("page-regressed", Config::page_regressed(1)),
        Entry::new("record-regressed", Config::record_regressed(1)),
        Entry::new("plane-outage", Config::plane_outage(1)),
        Entry::new("store-outage", Config::store_outage(1)),
        Entry::new("store-latency", Config::store_latency(1)),
        Entry::new("serving-outage", Config::serving_outage(1)),
        Entry::new("serving-latency", Config::serving_latency(1)),
        Entry::new("serving-unknown", Config::serving_unknown(1)),
        Entry::new("handoff", Config::handoff(1)),
        Entry::new("handoff-ended", Config::handoff_ended(1)),
        Entry::new("past-target", Config::past_target(1)),
        Entry::new("quorum-loss", Config::quorum_loss(1)),
        Entry::new("enroll-outage", Config::enroll_outage(1)),
        Entry::new("standby-across-flip", Config::standby_across_flip(1)),
    ];
    let crash = CrashCell::all().into_iter();
    entries.extend(crash.map(|cell| Entry::new(cell.name(), Config::crash(1, cell))));
    let replace = ReplaceCell::all().into_iter();
    entries.extend(replace.map(|cell| Entry::new(cell.name(), Config::replace(1, cell))));
    let unknown = Unknown::all().into_iter();
    entries.extend(unknown.map(|cell| Entry::new(cell.name(), Config::store_unknown(1, cell))));
    let restart = restarting::Cell::ALL.into_iter();
    entries.extend(restart.map(|cell| Entry::new(cell.name(), Config::restart(1, cell))));
    let takeover = restarting::Takeover::ALL.into_iter();
    entries.extend(takeover.map(|cell| Entry::new(cell.name(), Config::takeover(1, cell))));
    let successive = successive::Cell::ALL.into_iter();
    entries.extend(successive.map(|cell| Entry::new(cell.name(), Config::successive(1, cell))));
    entries
}

fn profile(config: &Config) -> String {
    match config.profile {
        Profile::Legal => "legal".into(),
        Profile::Arm(hostile) => hostile.name().into(),
        Profile::Hostile(plant, at) => format!("hostile:plant-{}-at-{at}", plant.code()),
    }
}

fn situation(text: &str) -> String {
    let text = text.strip_prefix("witness ").unwrap_or(text);
    let text = text.strip_suffix(" missing").unwrap_or(text);
    text.replace(' ', "-")
}

/// The catalog's line of a run: [`verdict_line`] of the verdicts its scenario judges, with the names of the
/// situations the run reached in brackets behind the two counts, in the order `hosts::situations` gives them and
/// as the situations line writes a name. A run that reached none prints `[]`. The `fleet-scenarios` row's judge
/// holds those names to the row's declaration for the scenario and counts the situations line from them.
pub(crate) fn line(name: &str, report: &Report) -> String {
    let scenario = report.config.scenario;
    let judged = |verdict: &str| scenario.judges(verdict);
    let reached: Vec<String> = (hosts::situations(report).into_iter())
        .filter(|(reached, _)| *reached)
        .map(|(_, text)| situation(text))
        .collect();
    format!(
        "{} [{}]; identity {}",
        judged_part(&format!("fleet: scenario {name}"), report, judged),
        reached.join(", "),
        report.identity,
    )
}

/// `head`, the root and the profile, each verdict `shown` selects with its word, the credit, the count of the
/// situations the run reached of those its scenario requires, and the identity.
pub(crate) fn verdict_line(head: &str, report: &Report, shown: impl Fn(&str) -> bool) -> String {
    format!(
        "{}; identity {}",
        judged_part(head, report, shown),
        report.identity
    )
}

/// A run's line up to its count of situations: `head`, the root and the profile, each verdict `shown` selects
/// with its word, the credit, and the count of the situations the run reached of those its scenario requires.
fn judged_part(head: &str, report: &Report, shown: impl Fn(&str) -> bool) -> String {
    let verdicts: Vec<String> = (report.verdicts.named().into_iter())
        .filter(|(verdict, _)| shown(verdict))
        .map(|(verdict, judged)| format!("{verdict} {}", judged.word()))
        .collect();
    let situations = hosts::situations(report);
    let reached = situations.iter().filter(|(reached, _)| *reached).count();
    format!(
        "{head} root {} profile {}: {}; credit {}; situations {reached} of {}",
        report.config.root,
        profile(&report.config),
        verdicts.join("; "),
        report.credit().word(),
        situations.len(),
    )
}

/// The lines of [`every_scenario`]: one a run, the count line and the situations line, then the digest line of each
/// entry on the first root, as [`root_digests`] prints it.
pub(crate) type Swept = (Vec<String>, Vec<String>);

/// Runs and replays every entry of the catalog on each of `roots`, as [`swept`] does.
///
/// # Errors
///
/// As [`swept`].
pub(crate) fn every_scenario(roots: std::ops::RangeInclusive<u64>) -> Result<Swept, String> {
    swept(&catalog(), roots)
}

/// Runs and replays each of `entries` on each of `roots` and returns one line a run, the count line and the
/// situations line, with the digest line of each entry on the first root.
///
/// # Errors
///
/// When a run stops, misses its entry's required outcome or replays to another report: the count of such runs, each
/// with its entry, its root and its reason ([`Entry::credited`]), then the report lines of the first that ran.
pub(crate) fn swept(
    entries: &[Entry],
    roots: std::ops::RangeInclusive<u64>,
) -> Result<Swept, String> {
    let (mut lines, mut digests, mut failed, mut first) =
        (Vec::new(), Vec::new(), Vec::new(), None);
    let mut reached: BTreeMap<String, u32> = BTreeMap::new();
    let (mut runs, mut legal, mut hostile) = (0u32, 0u32, 0u32);
    for entry in entries {
        for root in roots.clone() {
            runs += 1;
            let config = entry.on(root);
            let report = match run(&config) {
                Ok(report) => report,
                Err(stopped) => {
                    failed.push(format!("{} root {root}: {stopped:?}", entry.name));
                    continue;
                }
            };
            let replayed = replay(&config, &report.recording());
            for (hit, text) in hosts::situations(&report) {
                *reached.entry(situation(text)).or_default() += u32::from(hit);
            }
            lines.push(line(&entry.name, &report));
            if let Err(why) = entry.credited(&report, &replayed) {
                failed.push(format!("{} root {root}: {why}", entry.name));
                first.get_or_insert_with(|| report.lines().join("\n"));
                continue;
            }
            if root == *roots.start() {
                digests.push(digest_line(&entry.name, &report));
            }
            match entry.required {
                Required::Pass => legal += 1,
                Required::Hostile | Required::Fails(_) => hostile += 1,
            }
        }
    }
    if !failed.is_empty() {
        let first = first.unwrap_or_default();
        let count = failed.len();
        return Err(format!(
            "{count} of {runs} runs failed: {}\n{first}",
            failed.join("; ")
        ));
    }
    let (from, to) = (roots.start(), roots.end());
    lines.push(format!(
        "fleet: scenarios: {legal} legal runs passed and {hostile} hostile runs ended in their required outcome on roots {from} to {to}, each replayed to an equal report"
    ));
    let counts: Vec<String> = (reached.iter())
        .map(|(name, count)| format!("{name} {count}"))
        .collect();
    lines.push(format!("fleet: situations reached: {}", counts.join(", ")));
    Ok((lines, digests))
}

fn digest_line(name: &str, report: &Report) -> String {
    format!(
        "fleet: scenario-digest {name} root {}: {}; digest {}",
        report.config.root,
        report.credit().word(),
        report.digest()
    )
}

/// The digest line of every catalog entry on `root` ([`digests`]), then of the drawn cycles ([`cycles_digest`]).
///
/// # Errors
///
/// As [`digests`] and [`cycles_digest`].
pub(crate) fn root_digests(root: u64) -> Result<Vec<String>, String> {
    let mut lines = digests(&catalog(), root)?;
    lines.push(cycles_digest(root)?);
    Ok(lines)
}

/// Runs and replays each of `entries` on `root` and returns its digest line.
///
/// # Errors
///
/// For the first run that stops, its entry, the root and the `Stopped` value; for the first that misses its required
/// outcome or replays to another report, the entry, the root and the reason ([`Entry::credited`]), then the report's
/// lines.
pub(crate) fn digests(entries: &[Entry], root: u64) -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    for entry in entries {
        let config = entry.on(root);
        let ran = run(&config);
        let report = ran.map_err(|stopped| format!("{} root {root}: {stopped:?}", entry.name))?;
        let replayed = replay(&config, &report.recording());
        if let Err(why) = entry.credited(&report, &replayed) {
            let lines = report.lines().join("\n");
            return Err(format!("{} root {root}: {why}\n{lines}", entry.name));
        }
        lines.push(digest_line(&entry.name, &report));
    }
    Ok(lines)
}

/// The digest line of `Config::large`'s drawn cycles on `root`, which [`root_digests`] ends with.
///
/// # Errors
///
/// A run that stopped returns the name, the root and its `Stopped` value, a run without credit its report lines, and
/// a replay that stopped or differs the name, the root and the replay's result, as `credited_replay` returns them.
pub(crate) fn cycles_digest(root: u64) -> Result<String, String> {
    let report = super::credited_replay("cycles", &Config::large(root), run)?;
    Ok(digest_line("cycles", &report))
}
