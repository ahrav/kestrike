//! `check` runs every per-key and recovery judgment on one admitted history
//! and returns the first violation it finds.

use super::attempts::judge_attempts;
use super::bounds::SearchBudget;
use super::candidates::{
    ConstraintsOf, cross_tenure_deadlines, cross_timeline_orders, judge_candidates,
};
use super::clients::judge_clients;
use super::content::Geometry;
use super::custody::{ended_visibility, judge_custody};
use super::delivery::{Catalog, judge_deliveries};
use super::domain::{domain, domain_across_keys};
use super::history::{Admitted, History, admit_unbounded, judge};
use super::ids::{ClockSample, KeyId, ResourceId};
use super::ledger::judge_ledger;
use super::retention::{Joined, judge_retention};
use super::row::Row;
use super::search::linearize;
use super::tenure::{ActivationLog, Ordinals, Place, Reading, per_client_scope};
use super::verdict::{Activations, Inconclusive, Verdict, Violation};

/// The verdict of [`check`] on `history`, with what the orders of each key say of
/// every claim on a retained set where the history reached them.
pub(super) fn check_keeping(history: &History) -> (Verdict, Option<Joined>) {
    let mut joined = None;
    let verdict = judge(history, |admitted| {
        let budget = &mut SearchBudget::per_key();
        judge_admitted(admitted, Geometry::GOLDEN, budget, Some(&mut joined))
    });
    (verdict, joined)
}

pub(crate) fn check(history: &History) -> Verdict {
    check_within(history, Geometry::GOLDEN, &mut SearchBudget::per_key())
}

/// Judges `history` under `geometry` within `budget`. When `geometry` fails
/// [`Geometry::defines_windows`], the verdict is `Inconclusive::Geometry` and
/// no row is judged.
pub(crate) fn check_within(
    history: &History,
    geometry: Geometry,
    budget: &mut SearchBudget,
) -> Verdict {
    if !geometry.defines_windows() {
        return Verdict::Inconclusive(Inconclusive::Geometry {
            chunk: geometry.chunk,
            header: geometry.header,
        });
    }
    judge(history, |admitted| {
        judge_admitted(admitted, geometry, budget, None)
    })
}

fn judge_admitted(
    admitted: Admitted<'_>,
    geometry: Geometry,
    budget: &mut SearchBudget,
    keep: Option<&mut Option<Joined>>,
) -> Verdict {
    let all: Vec<&Row> = admitted.rows().iter().collect();
    let mut joint = SearchBudget::new(budget.limit());
    let verdict = judge_rows(
        &all,
        geometry,
        admitted.ordinals(),
        &mut joint,
        |_, ops, constrain| {
            budget.start_key();
            linearize(ops, &constrain(ops), budget)
        },
        |_, _| true,
        keep,
    );
    budget.beside(&joint);
    verdict
}

/// Judges the client acceptances of `history` alone, across any number of
/// keys. The client high-water rule spans every key of one shard, while
/// [`check`] admits at most `MAX_KEYS` keys a history, so a harness that
/// judges a wider history key by key judges its clients here once. Every
/// admission rule of `check` applies except the bounds on the history's rows
/// and keys: the domain rules judge the whole history, a label under two
/// keys and the holder bound included, and refuse before the activation
/// log does. Per-client ordinals are read as `check` reads them.
pub(crate) fn check_clients(history: &History) -> Result<(), Verdict> {
    let admitted = admit_unbounded(history).map_err(Verdict::Inconclusive)?;
    let all: Vec<&Row> = admitted.rows().iter().collect();
    let log = ActivationLog::of(&all);
    domain_across_keys(&all, log.as_ref().ok(), admitted.ordinals())
        .map_err(Verdict::Inconclusive)?;
    let log = log.map_err(Verdict::Inconclusive)?;
    let log = match admitted.ordinals() {
        Ordinals::Shared => log,
        Ordinals::PerClient => {
            if let Some(op) = per_client_scope(&all) {
                return Err(Verdict::Inconclusive(Inconclusive::PerClientScope { op }));
            }
            log.read(Reading::Lenient)
        }
    };
    log.reconcile(&all).map_err(Verdict::Inconclusive)?;
    judge_clients(&all, &log).map_err(Verdict::Violation)
}

/// `rows` by their response ordinals, so no judgment that takes them reads the
/// order in which a history stores its rows. Admission refuses a second row of one
/// ordinal ([`admit_rows`](super::history::admit_rows)). A row of [`implied_ends`]
/// alone shares one, with the row that implies it, and it stays behind that row.
pub(super) fn in_order<'r>(rows: impl Iterator<Item = &'r Row>) -> Vec<&'r Row> {
    let mut rows: Vec<&Row> = rows.collect();
    rows.sort_by_key(|row| row.responded);
    rows
}

pub(crate) fn implied_ends(live: &[&Row]) -> Vec<Row> {
    live.iter()
        .filter_map(|row| ended_visibility(row))
        .collect()
}

/// Judges `all` in order: the domain, the activation log and its tags, the
/// client acceptances of every evidence class, the recorded restores, the
/// upload attempts, each key's legal order through `search`, the
/// deliveries, custody, the recovery ledger and the retained sets, which
/// read the visibility ends slot releases imply beside the recorded rows;
/// the first failure is the verdict. An inconclusive per-key judgment
/// leaves the later judgments run, and their failure is the verdict before
/// that reason. Under
/// per-client `ordinals`, a row outside the per-client scope is
/// `PerClientScope`; otherwise the lenient reading's failure is the verdict,
/// and when the lenient reading finds none, the strict reading's failure is
/// `CrossClientOrder` and its pass is the verdict. A failure holds in every
/// order between timelines. A per-client pass holds under per-timeline
/// precedence and the recorded interleaving, and counts in
/// `cross_timeline_orders` the pairs that interleaving orders across
/// timelines.
pub(crate) fn judge_rows(
    all: &[&Row],
    geometry: Geometry,
    ordinals: Ordinals,
    joint: &mut SearchBudget,
    mut search: impl FnMut(
        KeyId,
        &[&Row],
        ConstraintsOf<'_>,
    ) -> Result<Result<(), Violation>, Inconclusive>,
    ends: impl Fn(&Row, ResourceId) -> bool,
    keep: Option<&mut Option<Joined>>,
) -> Verdict {
    let log = ActivationLog::of(all);
    if let Err(reason) = domain(all, log.as_ref().ok(), ordinals) {
        return Verdict::Inconclusive(reason);
    }
    let log = match log {
        Ok(log) => log,
        Err(reason) => return Verdict::Inconclusive(reason),
    };
    let log = match ordinals {
        Ordinals::Shared => log,
        Ordinals::PerClient => {
            if let Some(op) = per_client_scope(all) {
                return Verdict::Inconclusive(Inconclusive::PerClientScope { op });
            }
            log.read(Reading::Lenient)
        }
    };
    if let Err(reason) = log.reconcile(all) {
        return Verdict::Inconclusive(reason);
    }
    let verdict = judge_in(all, geometry, &log, joint, &mut search, &ends, keep);
    if ordinals == Ordinals::Shared || !matches!(verdict, Verdict::Pass(_)) {
        return verdict;
    }
    match judge_in(
        all,
        geometry,
        &log.read(Reading::Strict),
        joint,
        &mut search,
        &ends,
        None,
    ) {
        Verdict::Violation(violation) => {
            Verdict::Inconclusive(Inconclusive::CrossClientOrder { op: violation.op })
        }
        Verdict::Pass(mut activations) => {
            activations.cross_timeline_orders = cross_timeline_orders(all, &log);
            Verdict::Pass(activations)
        }
        judged => judged,
    }
}

fn judge_in(
    all: &[&Row],
    geometry: Geometry,
    log: &ActivationLog,
    joint: &mut SearchBudget,
    search: &mut impl FnMut(
        KeyId,
        &[&Row],
        ConstraintsOf<'_>,
    ) -> Result<Result<(), Violation>, Inconclusive>,
    ends: &impl Fn(&Row, ResourceId) -> bool,
    keep: Option<&mut Option<Joined>>,
) -> Verdict {
    let live: Vec<&Row> = all
        .iter()
        .copied()
        .filter(|row| !row.evidence.is_recovery())
        .collect();
    let mut activations = Activations::default();
    activations.unrecorded_targets = live
        .iter()
        .filter(|row| matches!(log.place(row), Place::AtLeast(_)))
        .count() as u32;
    let ended = implied_ends(&live);
    let searched = in_order(live.iter().copied().chain(ended.iter()));
    activations.cross_tenure_deadlines = cross_tenure_deadlines(&searched, log);
    let judged = judge_clients(all, log)
        .and_then(|()| log.judge_restores(&live))
        .and_then(|()| judge_attempts(&live, &mut activations));
    if let Err(failure) = judged {
        return Verdict::Violation(failure);
    }
    let catalog = match Catalog::build(&live) {
        Ok(catalog) => catalog,
        Err(reason) => return Verdict::Inconclusive(reason),
    };
    // One order that bears out a key's retained sets is a legal order of its
    // operations, so the key search is asked where no such order stands.
    let retained = in_order(all.iter().copied().chain(ended.iter()));
    let joined = Joined::of(&retained, log, joint, keep.is_some());
    let unjoined = |key, ops: &[&Row], constrain: ConstraintsOf<'_>| {
        if joined.bears_out(key) {
            return Ok(Ok(()));
        }
        if !joined.leaves_unread(key) {
            return search(key, ops, constrain);
        }
        // No order of such a key was read for the sample that an end by expiry rests on, and the
        // key search knows none that is open beside the end. So each end stands here as if its
        // deadline had passed, and a failure that is left rests on no sample.
        let lapsed = |row: &Row| {
            let mut row = row.clone();
            if row.ends_by_expiry() {
                row.clock = Some(ClockSample::Seconds(u64::MAX));
            }
            row
        };
        let lapsed: Vec<Row> = ops.iter().map(|row| lapsed(row)).collect();
        search(key, &lapsed.iter().collect::<Vec<_>>(), constrain)
    };
    let uncertain = match judge_candidates(&searched, log, &mut activations, unjoined) {
        Err(reason) => Some(reason),
        Ok(Err(failure)) => return Verdict::Violation(failure),
        Ok(Ok(())) => None,
    };
    let judged = judge_deliveries(&live, &catalog, geometry, &mut activations)
        .and_then(|()| judge_custody(&live, &mut activations, ends))
        .and_then(|()| judge_ledger(all, &mut activations))
        .and_then(|()| judge_retention(&retained, log, &joined, &mut activations));
    if let Some(keep) = keep {
        *keep = Some(joined);
    }
    match judged.map(|bound| Inconclusive::foremost(uncertain, bound)) {
        Err(failure) => Verdict::Violation(failure),
        Ok(Some(reason)) => Verdict::Inconclusive(reason),
        Ok(None) => Verdict::Pass(activations),
    }
}
