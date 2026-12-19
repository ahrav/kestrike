//! The fleet world's sweep profiles: a profile whose run is one run of a fleet scenario
//! (`net::takeover_history_tests::fleet`) under the manifest's root, with the fleet's report mapped to the
//! bundle's terminal.
//!
//! `fleet-standby-across-flip` runs `Config::standby_across_flip` and judges the obligation record
//! `admitted-set-enrollment-is-not-ownership` in its last clause: when a flip's shard write lands between a
//! standby's reads and its volume write, the standby's attach record returns no witness. The fleet scripts that
//! order and its report holds the verdict of the zone loop's step (`hosts::Scenario::StandbyAcrossFlip`).
//!
//! The mapping keeps premises apart from the judgment:
//!
//! - a report with credit pass is a complete pass, with the Contain obligation fired once the flip applied
//!   inside the step, which is the scenario's `flip-across-standby-write` witness. A bundle's violation names one
//!   of the oracle's eight obligations, and Contain is the one whose rule this property is a case of: an
//!   unauthorized state produces the typed rejection before a prohibited effect, here the step's refusal ahead of
//!   an attach request on a volume the shard has left;
//! - a report that fails the scenario's witness rule is a violation of Contain under [`DISPLACED_WITNESS`];
//! - a report that fails another fleet rule or misses a witness is unsuccessful under that rule's or witness's
//!   text. The profile judges the one property: the fleet's other rules are judged by the fleet's own lanes, and a
//!   sweep counts such a run uncredited under the text;
//! - a run for which the fleet returned no report is unsuccessful under [`STALLED`] when a wait passed its turn
//!   budget, which leaves its verdicts undecided, and under [`STOPPED`] for any other stop.
//!
//! `fleet-standby-across-flip-advanced` is the control: the same run with the step's verdict in the report replaced
//! by `Advance`, the verdict a step gives a witness, before the report is judged. The plant takes effect in a
//! run whose flip formed, which ends in the violation, or unsuccessful under the control's unseen text should the
//! report pass; a run whose flip did not form ends unsuccessful under the control's no-effect text.
//!
//! The fleet draws its own decisions from its root and keeps its own tape. The bundle's chooser makes one
//! decision, the fleet's root, an entropy draw at [`ROOT`], so the bundle's tape names the run and a replay feeds
//! the fleet the recorded root; the bundle records no turn. Its work counts that decision, the fleet's rounds as
//! turns, the fleet's recorded decisions as progress and the zone loop's clock at its last round as virtual time.
//! The fleet takes no bound of rounds from outside, so the manifest's turn limit is applied to that count: a run
//! whose rounds pass it ends inconclusive at the limit, with no credit, as a run of a turn loop does. A stalled
//! run counts the round its wait ended at.

use std::cell::RefCell;
use std::rc::Rc;

use crate::failover::zone_loop::actuate::Verdict as StepVerdict;
use crate::oracle::Obligation;
use crate::sim::action::Profile;
use crate::sim::choice::{Chooser, Domain, Site};
use crate::sim::trace::{Infrastructure, Outcome, Terminal, bit};
use crate::sim::turn::{Defect, End, Hook, Limit, Limits, Report, record};

use super::super::observe::Failure;
use super::super::takeover_history_tests::cycles::Verdict;
use super::super::takeover_history_tests::fleet::reconcile::loop_now;
use super::super::takeover_history_tests::fleet::{self, Config, hosts};
use super::bundle::{Scenario, Violated};
use super::cluster::unmet;
use super::{Plan, QUIET, WorldKind};

/// The rule of a standby's attach record that returned its witness across a flip, as the fleet scenario's outcome
/// names it.
pub(crate) const DISPLACED_WITNESS: &str =
    "a standby's attach record returned its witness on a volume a flip displaced";

/// The text a run ends unsuccessful under when the fleet returned no report for another reason than a stall: a
/// bound of its topology or an episode its profile refuses (`fleet::Stopped::Shape`,
/// `fleet::Stopped::Inadmissible`). The profile's scenario has a fixed shape and script, so no root reaches
/// either, and `fleet::run` records its own draws, so it refuses none: a run under this text is a harness defect.
pub(crate) const STOPPED: &str = "the fleet stopped before its report";

/// The text a run ends unsuccessful under when a wait of the fleet passed its turn budget
/// (`fleet::Stopped::Stalled`). The fleet returned no report, so the run's verdicts are undecided: the stall is a
/// liveness result of the fleet on that root, which a rerun of the fleet at the root names by shard, wait and
/// round, and no refusal of the harness.
pub(crate) const STALLED: &str = "a fleet wait passed its turn budget";

/// The profile's one decision site, where the bundle's chooser draws the fleet's root.
pub(crate) const ROOT: Site = Site {
    domain: Domain::Entropy,
    actor: 0,
    site: 1,
};

/// The fleet profiles' decision sites.
pub(crate) fn sites() -> [Site; 1] {
    [ROOT]
}

/// One fleet profile: its name and whether it is the control.
#[derive(Debug)]
pub(crate) struct Shape {
    pub(crate) name: &'static str,
    pub(crate) control: bool,
}

/// The fleet profiles, the healthy one first.
pub(crate) const PROFILES: [Shape; 2] = [
    Shape {
        name: "fleet-standby-across-flip",
        control: false,
    },
    Shape {
        name: "fleet-standby-across-flip-advanced",
        control: true,
    },
];

/// The scenario a fleet profile's name selects: a profile that declares no action, and a plan naming the shape.
pub(super) fn named(name: &str, root: u64) -> Option<Scenario> {
    let shape = PROFILES.iter().find(|shape| shape.name == name)?;
    let profile = Profile {
        name: shape.name,
        declared: Vec::new(),
        root,
    };
    let plan = Plan {
        world: WorldKind::Fleet(shape),
        ..QUIET
    };
    Some((profile, plan, |_| false))
}

/// What a fleet profile's run left: the controller's record of it, the chooser, which drew the fleet's root, the
/// run's failure, and whether the scenario's flip applied inside the standby's step.
pub(super) struct Ran {
    pub(super) report: Report,
    pub(super) draws: Rc<RefCell<Chooser>>,
    pub(super) failure: Option<Failure>,
    pub(super) crossed: bool,
}

/// Draws the fleet's root from `chooser`, runs `shape`'s fleet scenario under it and judges its report. `hook`
/// receives the run's record and that one choice before the fleet starts: the profile's record, the fleet
/// configuration's text and `limits`. A root the chooser refuses ends the run as a defect before the fleet starts.
/// A run whose fleet rounds pass `limits.total` ends inconclusive at that limit and is not judged; the fleet has
/// no turn loop of the bundle's, so the same-time and no-progress limits bound nothing in it.
pub(super) fn run(
    chooser: Chooser,
    profile: &Profile,
    shape: &'static Shape,
    limits: Limits,
    hook: &mut impl Hook,
) -> Ran {
    let ended = |end: End, rounds: u64, decisions: u64| Report {
        record: Vec::new(),
        turns: Vec::new(),
        turn_count: rounds,
        end,
        progress: decisions,
        wall: std::time::Duration::ZERO,
        virtual_us: loop_now(rounds),
        skipped_us: 0,
    };
    let draws = Rc::new(RefCell::new(chooser));
    let incarnation = draws.borrow_mut().launch(ROOT.actor);
    let mut drawn = [0; 8];
    let refused = draws.borrow_mut().bytes(ROOT, incarnation, &mut drawn);
    let config = configured(drawn);
    let text = format!("{config:?}");
    hook.begin(
        &record(profile, None, text.as_bytes(), limits),
        draws.borrow().recorded(),
    );
    if let Err(error) = refused {
        return Ran {
            report: ended(End::Defect(Defect::Choice(error)), 0, 0),
            draws,
            failure: None,
            crossed: false,
        };
    }
    let done = |rounds: u64, decisions: u64| ended(End::Done, rounds, decisions);
    let mut report = match fleet::run(&config) {
        Ok(report) => report,
        Err(stop) => {
            let (failure, rounds) = stopped(&stop);
            if rounds > limits.total {
                return Ran {
                    report: ended(End::Inconclusive(Limit::Total), limits.total, 0),
                    draws,
                    failure: None,
                    crossed: false,
                };
            }
            return Ran {
                report: done(rounds, 0),
                draws,
                failure: Some(failure),
                crossed: false,
            };
        }
    };
    // The fleet takes no bound of rounds from outside, so the manifest's turn limit is applied to the run's count:
    // a run whose rounds pass the limit ends inconclusive at it, as a run of a turn loop does, and is not judged.
    if report.rounds > limits.total {
        return Ran {
            report: ended(End::Inconclusive(Limit::Total), limits.total, 0),
            draws,
            failure: None,
            crossed: false,
        };
    }
    let crossed = report.recon.across.is_some_and(|across| across.crossed);
    // The control's plant, which takes effect where the flip formed: the report holds the step's row as advanced.
    let planted = shape.control && crossed;
    if planted && let Some(across) = &mut report.recon.across {
        across.verdict = Some(StepVerdict::Advance);
    }
    Ran {
        report: done(report.rounds, report.decisions),
        draws,
        failure: ending(shape.control, planted, report.credit()),
        crossed,
    }
}

/// Fleet roots start at one, so a zero draw selects root one.
fn configured(drawn: [u8; 8]) -> Config {
    Config::standby_across_flip(u64::from_le_bytes(drawn).max(1))
}

/// The fleet-root tape format consists of a single eight-byte fill decision.
pub(super) fn recorded_root(tape: &[u8]) -> Option<u64> {
    let draws = crate::sim::choice::draws(tape)?;
    let [draw] = draws.as_slice() else {
        return None;
    };
    let drawn = <[u8; 8]>::try_from(draw.bytes.as_slice()).ok()?;
    draw.fill.then(|| configured(drawn).root)
}

pub(super) const PLANTED: &str = "fleet: this profile is a control: it judges the report above with the step's \
    verdict replaced by Advance where the flip applied inside the step, so the credit above is the fleet's own";

/// `report_lines` returns `None` for an unlisted `name`. For a listed `name`, `root` determines the fleet
/// configuration. A run whose rounds pass `turns`, the manifest's turn limit, ends with the line that names
/// the limit, as [`run`] ends such a run inconclusive, and any other control's lines end with [`PLANTED`].
pub(super) fn report_lines(name: &str, root: u64, turns: u64) -> Option<Vec<String>> {
    let shape = PROFILES.iter().find(|shape| shape.name == name)?;
    let (mut lines, rounds) = match fleet::run(&configured(root.to_le_bytes())) {
        Ok(report) => (report.lines(), report.rounds),
        Err(stop) => {
            let line = format!("fleet: stopped ahead of its report: {stop:?}");
            (vec![line], stopped(&stop).1)
        }
    };
    if rounds > turns {
        lines.push(format!(
            "fleet: the run's {rounds} rounds pass the manifest's turn limit of {turns}: the bundle's run ended \
            inconclusive at that limit, and the lines above went unjudged"
        ));
    } else if shape.control {
        lines.push(PLANTED.into());
    }
    Some(lines)
}

/// The failure of a run for which the fleet returned no report, and the fleet rounds the run counts: unsuccessful
/// under [`STALLED`] for a wait that passed its turn budget, with the round the wait ended at, and under
/// [`STOPPED`] for any other stop, which precedes the first round. A stalled run's tape is dropped, so its report
/// counts no decision of the fleet.
fn stopped(stop: &fleet::Stopped) -> (Failure, u64) {
    let (text, rounds) = match stop {
        fleet::Stopped::Stalled(stall) => (STALLED, stall.round),
        fleet::Stopped::Shape(_)
        | fleet::Stopped::Identity { .. }
        | fleet::Stopped::Choice(_)
        | fleet::Stopped::Inadmissible(_) => (STOPPED, 0),
    };
    (Failure::Unsuccessful(text), rounds)
}

/// The failure a fleet report's `credit` gives its run, `None` for a pass. A control whose plant took no effect
/// ends unsuccessful under the no-effect text whatever the credit, and one whose `planted` report passes under the
/// unseen text. The scenario's witness rule is the one violation; any other failed rule, an inconclusive verdict
/// and a missed witness are unsuccessful under their text.
fn ending(control: bool, planted: bool, credit: Verdict) -> Option<Failure> {
    match credit {
        _ if control && !planted => unmet(End::Done, false),
        Verdict::Pass if control => unmet(End::Done, true),
        Verdict::Pass => None,
        Verdict::Fail(rule, _) if rule == hosts::DISPLACED_WITNESS => {
            Some(Failure::Violation(Obligation::Contain, DISPLACED_WITNESS))
        }
        Verdict::Fail(rule, _) | Verdict::Inconclusive(rule) | Verdict::Unrun(rule) => {
            Some(Failure::Unsuccessful(rule))
        }
    }
}

/// A fleet run's terminal and violation. A run that ended in a defect is infrastructure. The Contain obligation
/// is required and fires once the flip applied inside the step; a violation is complete under its rule, any other
/// failure is unsuccessful, and a run with no failure passes.
pub(super) fn judge(ran: &Ran) -> (Terminal, Option<Violated>) {
    let required = bit(Obligation::Contain);
    let fired = if ran.crossed { required } else { 0 };
    let complete = |outcome| Terminal::Complete {
        outcome,
        fired,
        required,
    };
    if matches!(ran.report.end, End::Defect(_)) {
        return (Terminal::Infrastructure(Infrastructure::Defect), None);
    }
    if matches!(ran.report.end, End::Inconclusive(_)) {
        return (complete(Outcome::Inconclusive), None);
    }
    match &ran.failure {
        Some(failure @ Failure::Violation(..)) => (
            complete(Outcome::Violation),
            Some(Violated::Observed(failure.clone())),
        ),
        Some(_) => (complete(Outcome::Unsuccessful), None),
        None => (complete(Outcome::Pass), None),
    }
}

#[cfg(test)]
mod tests;
