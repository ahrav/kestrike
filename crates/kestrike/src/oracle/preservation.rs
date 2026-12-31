//! Positive preservation across host loss. [`check`](super::checker::check)
//! keeps a miss legal, so a recovery that restores its retained set and then
//! answers every lookup with a miss passes it. [`preserved`] judges the
//! stronger claim a retention witness needs: every member of an activation's
//! retained set is served, or is accounted to recorded damage: on one of its
//! own units, or on a journal block that a refusal of the activation's load
//! of the whole cut names.
//!
//! The retained set is the one [`retention`](super::retention) judges: the
//! entries the activation's cut captured, less those an acknowledged
//! invalidation, a supersession or a recorded expiry, eviction or
//! visibility end removed,
//! and less the live-only entries, which that module defines and which no
//! account counts as a member.
//! Retention removes an entry for an effect below the activated tenure, an
//! expiry, an eviction or a visibility end counting when recorded behind the
//! capture and before the activation, a visibility end only where it reports
//! no removal ahead of the capture, and for
//! an invalidation in the activated tenure where that tenure never restores
//! the entry. No
//! other effect removes an entry: a member that an acknowledged
//! invalidation, a publication of another label of its key, an expiry or an
//! eviction ends after its restore and before a lookup serves it stays in
//! the set unserved, and the judgment fails it unless damage excuses it. A
//! history that applies such an effect to a member serves the member first.
//! An entry that leaves the set only through a cancelled or timed-out
//! publication, replacement or invalidation, which may or may not have
//! landed, is an unknown exclusion where no fact row settles it, since the
//! history records no evidence that the entry left. So is an entry outside
//! the set that is
//! live-only once candidates and removals are read without those rows, except
//! the publications and
//! replacements of a captured key and label, and not in the whole history:
//! the clock sample of a row left out can be what rules out the entry's
//! witnessed publication. The key search orders the whole history in both
//! views. The judgment is inconclusive for the first unknown exclusion once
//! `check` passes and every member of each activation is served or excused. A
//! cancelled or timed-out publication or
//! replacement of a captured entry's own label is a known effect: the
//! capture shows that a publication of that label landed, and the
//! publication's version decides which interval invalidations cover the
//! entry. Where which of two attempts at a captured label landed decides
//! whether another entry of the key was superseded, the account names no
//! unknown exclusion.
//! Under a live cancelled or timed-out invalidation of the entry's key
//! invoked ahead of the activation, a fact row of that key and the entry's
//! label recorded ahead of the activation can decide whether the entry is a
//! member; a row with no such invalidation decides nothing here. A
//! `RecoveryExclusion` row, on either side of the invalidation, states that a
//! committed coverage page covers the entry or that the load applies a whole
//! record of its removal: the entry is no member, whatever binding stands
//! beside it, and in the activated tenure a restore of it from the activated
//! cut fails, as does a hit of it in that tenure behind the activation,
//! unless a live publication or replacement of its key and label may take
//! hold in that very tenure and was invoked ahead of the hit's answer. A
//! `Binding` row states that neither holds for the invalidations invoked
//! ahead of the row: with no exclusion beside it, an entry that the retained
//! set holds once those of them that can take hold below the first tenure
//! activated behind that row alone are left out is a member. An entry that
//! unknown outcomes alone remove stays inconclusive with no such row, with a
//! binding that leaves an unknown removal of it standing, and with both
//! rows, the binding behind such an invalidation, where neither that restore
//! nor that hit stands. Whoever records an exclusion has read the page behind
//! the activated tenure's fence of it or the media of a tenure that is
//! fenced. Whoever records a binding has read both: the page behind the fence
//! of the first tenure activated behind the row, and the media of every
//! tenure below that one, each fenced by then. So no write of a lost owner
//! lands behind the read; the order of the rows cannot show an invalidation
//! that was in flight at an earlier one.
//! Acknowledged effects that remove an entry
//! in only some legal orders, such as an invalidation or replacement that
//! overlaps the entry's publication, or an acknowledged invalidation in the
//! activated tenure after a miss of the key of an entry that tenure never
//! restores, remove it from the set here as they do in retention, so the
//! judgment does not report them. A member is served when a lookup tagged
//! with the activated tenure or a later one, answered after the activation,
//! hits its label, and that lookup's delivery completes, with the client
//! accepting both wherever the history records its decision; `check` has
//! judged the delivered bytes against the label's content. A member is
//! excused when a damage row names its row unit or its payload unit, or the
//! unit that a `LoadRefused` row of the activation names (the
//! retention module states the rule, [`damages`]), is
//! recorded after its capture, is tagged at or below the activated tenure,
//! and precedes the first lookup of the member's key answered at or above
//! that tenure after the activation, or the tenure's first such lookup when
//! the key was never looked up. The bound is the member's own key's first
//! lookup because damage recorded after that lookup cannot explain what it
//! answered; retention's bound, the tenure's first lookup of any key, is a
//! conservative tenure-wide choice, and it bounds here as well a damage row
//! that excuses by a `LoadRefused` row. A damage row stops excusing a member by
//! the member's own unit once that unit was read whole after it, as the
//! retention module
//! states. A damage row that names
//! no unit states the loss of the whole volume, which a cut-naming
//! activation contradicts, so it excuses nothing. The caller records damage
//! rows from the faults it injected, so recovery's own loss report excuses
//! nothing: a `LoadRefused` row excuses no member without the damage row of
//! the unit it names.
//!
//! A lookup counts as a lookup of the member's key when the lookup asks for
//! that key, or acquires an entry of that key as a colliding candidate. Only
//! live lookups count: a recovery-ledger lookup serves no member and sets no
//! damage bound.
//!
//! An activation whose own tenure dropped its cut has an empty retained set
//! (`retention`), so its account holds no member. The account's `dropped`
//! is the number of entries that cut captured before the activation, an
//! entry that an earlier effect had removed from the retained set
//! included. An entry counts once, by its key and label, however many
//! capture rows of the cut name it. A capture of the cut recorded after the
//! activation does not count, though the retention rule reads the dropped
//! cut's entries up to the drop when it judges a later hit. The count is 0
//! for a cut the tenure did not drop, and the judgment reads it nowhere.

use super::action::ActionKind;
use super::checker::{check, implied_ends};
use super::evidence::DurableFact;
use super::history::History;
use super::ids::{KeyId, Label, OpId, Ordinal, Tenure};
use super::ledger::EXCLUSION_REVIVED;
use super::obligation::Obligation;
use super::outcome::Outcome;
use super::retention::{
    captured_in, damaged_before, damages, dropped_count, excluded_by_unknown, publications,
    readings, refusals, retained_set, retained_without, segments,
};
use super::row::Row;
use super::tenure::{Activation, ActivationLog};
use super::verdict::{Inconclusive, Verdict, Violation};

/// The rule [`preserved`] fails when no GET of an activation served a retained member that no damage excuses.
pub(crate) const NEVER_SERVED: &str =
    "a retained entry outside every damage set was never served after host loss";

/// One activation's account: its retained set, split by what became of each
/// member, and the count of the entries that a cut its own tenure dropped
/// captured before the activation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Preserved {
    pub(crate) tenure: Tenure,
    /// The members of the retained set.
    pub(crate) members: u32,
    /// The members served, and the bytes each one's first hit with a
    /// complete delivery carried.
    pub(crate) served: u32,
    pub(crate) served_bytes: u64,
    /// The members never served whose loss recorded damage accounts for.
    pub(crate) excused: Vec<(KeyId, Label)>,
    /// The entries the activation's cut captured before it, where the
    /// activation's own tenure dropped that cut, and 0 otherwise. A dropped
    /// cut has no member, so `members` alone reads it like a cut that
    /// captured nothing; this count says what the drop gave up at the
    /// activation. An entry counts once, by its key and label, however many
    /// capture rows of the cut name it, where `members` counts each capture
    /// row of the retained set. Every captured entry counts, one that an
    /// effect below the tenure had removed from the retained set included,
    /// so the count is at least the number of distinct entries the tenure
    /// would have had to restore. A capture of the cut recorded after the
    /// activation does not count, though the retention rule reads the
    /// dropped cut's entries up to the drop when it judges a later hit.
    pub(crate) dropped: u32,
}

/// Judges `history` with [`check`], then every activation that names a cut:
/// one [`Preserved`] per such activation, in activation order.
///
/// # Errors
///
/// The verdict of `check` when it is not a pass; then a `Restart` violation
/// naming the first member of a retained set that was neither served nor
/// excused, in any activation, of a key that is not withheld; then
/// `Inconclusive::Republished` with the
/// row of the first reading that a point gives for a label that was
/// attempted again ([`readings`]): `check` passes in every reading, and
/// the account of that key, which reads the rows as they stand alone, is
/// withheld, so no entry of that key is a member, a revived exclusion or
/// an unknown one here, and two keys can both be withheld; then
/// `UnknownExclusion` naming the first
/// captured entry whose exclusion from a retained set rests on an unknown
/// outcome; then the reason of a key search that stopped without an answer.
/// A `Restart` violation of an activation names a revived exclusion ahead of
/// an unserved member, and an entry that a fact row settles ([`last_read`])
/// is no unknown one.
pub(crate) fn preserved(history: &History) -> Result<Vec<Preserved>, Verdict> {
    let verdict = check(history);
    if !matches!(verdict, Verdict::Pass(_)) {
        return Err(verdict);
    }
    let all: Vec<&Row> = history.rows().iter().collect();
    let live = all.iter().copied();
    let mut live: Vec<&Row> = live.filter(|row| !row.evidence.is_recovery()).collect();
    let ended = implied_ends(&live);
    live.extend(&ended);
    let rows: Vec<&Row> = all.iter().copied().chain(&ended).collect();
    let log = ActivationLog::of(&rows).map_err(Verdict::Inconclusive)?;
    // A label that was attempted again behind a point that gives a
    // reading: the account of its key, read from the rows as they stand
    // alone, is withheld. The publication that the reading refuses
    // names the key.
    let withheld: Vec<(Option<KeyId>, OpId)> = (readings(&rows, &log, None).into_iter())
        .map(|(copies, op)| {
            let refused = (copies.iter())
                .find(|(row, _)| matches!(row.kind, ActionKind::Publish | ActionKind::Replace));
            (refused.and_then(|(row, _)| row.key()), op)
        })
        .collect();
    let mut judged = Vec::new();
    let mut unknown = None;
    let stopped = std::cell::Cell::new(None);
    for activation in log.activations() {
        let Some(cut) = activation.cut else {
            continue;
        };
        let retained = retained_set(&rows, &log, activation, &stopped);
        let unknown_at = |entry| excluded_by_unknown(&rows, &log, activation, entry, &stopped);
        let mut members = Vec::new();
        for entry in captured_in(&rows, activation, cut) {
            if withheld.iter().any(|&(key, _)| key == entry.key()) {
                continue;
            }
            let last = |fact| last_read(&rows, activation, entry, fact);
            let speaks = |at| !unanswered(&live, entry, at).is_empty();
            let read = last(DurableFact::Binding);
            let excluded = last(DurableFact::RecoveryExclusion).is_some() && speaks(activation.at);
            if excluded {
                if let Some(row) = revived(&live, &log, activation, entry) {
                    return Err(Verdict::Violation(Violation {
                        obligation: Obligation::Restart,
                        op: row.op,
                        rule: rule!(EXCLUSION_REVIVED),
                    }));
                }
                if read.is_some_and(speaks) && !among(&retained, entry) && unknown_at(entry) {
                    unknown = unknown.or(Some(entry.op));
                }
            } else if among(&retained, entry)
                || read.is_some_and(|read| {
                    bound(&rows, &live, &log, activation, entry, read, &stopped)
                })
            {
                members.push(entry);
            } else if unknown_at(entry) {
                unknown = unknown.or(Some(entry.op));
            }
        }
        let mut account = Preserved {
            tenure: activation.tenure,
            members: 0,
            served: 0,
            served_bytes: 0,
            excused: Vec::new(),
            dropped: dropped_count(&rows, &log, activation),
        };
        let refused = refusals(&rows, &log, activation);
        for entry in members {
            account.members += 1;
            let named = entry.key().zip(entry.label);
            let named = named.expect("a member of a retained set names its key and label");
            if let Some(delivery) = served_by(&rows, &log, activation, entry) {
                account.served += 1;
                account.served_bytes += delivery.payload.as_ref().map_or(0, Vec::len) as u64;
            } else if excused_by_damage(&rows, &log, activation, &refused, entry) {
                account.excused.push(named);
            } else {
                return Err(Verdict::Violation(Violation {
                    obligation: Obligation::Restart,
                    op: entry.op,
                    rule: rule!(NEVER_SERVED),
                }));
            }
        }
        judged.push(account);
    }
    if let Some(&(_, op)) = withheld.first() {
        return Err(Verdict::Inconclusive(Inconclusive::Republished { op }));
    }
    let unknown = unknown.map(|op| Inconclusive::UnknownExclusion { op });
    match unknown.or(stopped.get()) {
        Some(reason) => Err(Verdict::Inconclusive(reason)),
        None => Ok(judged),
    }
}

fn among(set: &[&Row], row: &Row) -> bool {
    set.iter().any(|of| std::ptr::eq(*of, row))
}

/// When the last `fact` row of captured `entry`'s key and label ahead of
/// `activation` was recorded. The row is taken by its key, its label and its
/// place: this holds neither its hypothesis and device profile nor whether
/// the recovery ledger would count it.
///
/// An exclusion stays true once it is true, whatever other effect was open,
/// whatever binding stands beside it and on whichever side of the
/// invalidation it was read: a committed page that covers the entry, or the
/// applied removal of its frozen identity, removes it. So it counts for each
/// unanswered invalidation invoked ahead of the activation. An exclusion
/// counts at each later activation of the cut as well, also where the record
/// that it states was damaged behind it; no history here records such
/// damage. A binding says of those invoked ahead of its own row alone that
/// they left the entry in place.
fn last_read(
    rows: &[&Row],
    activation: &Activation,
    entry: &Row,
    fact: DurableFact,
) -> Option<Ordinal> {
    let recorded = rows.iter().filter(|row| {
        row.kind == ActionKind::Persistence
            && row.records_event()
            && row.fact == Some(fact)
            && row.key() == entry.key()
            && row.label == entry.label
    });
    let ahead = recorded.filter_map(|row| row.responded);
    ahead.filter(|&at| at < activation.at).max()
}

/// The cancelled and timed-out invalidations of captured `entry`'s key among
/// the `live` rows that were invoked ahead of `at`. A cancellation or a
/// timeout bounds no effect, so the invocation places one.
fn unanswered<'r>(live: &[&'r Row], entry: &Row, at: Ordinal) -> Vec<&'r Row> {
    let of_key = live.iter().copied().filter(|row| {
        row.kind == ActionKind::Invalidate && row.pending_effect() && row.key() == entry.key()
    });
    of_key.filter(|row| row.invoked < Some(at)).collect()
}

/// Whether the binding of captured `entry` recorded at `read` makes it a
/// member at `activation`: the retained set holds the entry once the
/// invalidations that the binding settles are left out of the rows. It
/// settles those invoked ahead of it that can take hold only below the tenure
/// whose fence it was read behind, the first one activated behind it. One
/// that may take hold there or above may have removed the entry behind the
/// read, so its row stays. A publication of another label whose own clock
/// sample fits no clock of its fill's tenure takes no hold and removes
/// nothing here. The retained set is read on the rows without the settled
/// invalidations while the key search orders the whole history
/// ([`retained_without`]): a row left out can still explain a hit, and it
/// makes no decided key undecided. A search that stops keeps its reason in
/// `stopped`.
fn bound(
    rows: &[&Row],
    live: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    entry: &Row,
    read: Ordinal,
    stopped: &std::cell::Cell<Option<Inconclusive>>,
) -> bool {
    let fenced = (log.activations().iter())
        .find(|later| later.at > read)
        .map(|later| later.tenure);
    let mut settled = unanswered(live, entry, read);
    settled.retain(|row| {
        let taken = segments(live, row, log);
        taken.is_none_or(|(_, high)| Some(high) < fenced)
    });
    if settled.is_empty() {
        return false;
    }
    retained_without(rows, &settled, log, activation, entry, stopped)
}

/// The first row of `activation`'s tenure that shows captured `entry` held
/// by the activation's load: a restore of it from the activated cut, or a
/// hit of it, unless a live publication or replacement of its key and label
/// may take hold in that very tenure and was invoked ahead of the hit's
/// answer. Such a publication excuses the hit also where its deadline, the
/// tenure's clock, a covering invalidation or the capture itself, which shows
/// that the label had landed already, tells that it did not supply it. `live`
/// holds the history's live rows.
fn revived<'r>(
    live: &[&'r Row],
    log: &ActivationLog,
    activation: &Activation,
    entry: &Row,
) -> Option<&'r Row> {
    let published = publications(live, log, entry);
    live.iter().copied().find(|row| {
        row.acquired_key() == entry.key()
            && row.label == entry.label
            && log.tag(row) == activation.tenure
            && match (row.kind, row.outcome) {
                (ActionKind::Restore, _) => row.records_event() && row.cut == activation.cut,
                (ActionKind::Lookup, Some(Outcome::Hit)) => {
                    (published.iter()).all(|&(by, segment)| {
                        segment != activation.tenure || row.interval().1 <= by.interval().0
                    })
                }
                _ => false,
            }
    })
}

/// Whether `lookup` is a live lookup tagged at or above `activation`'s
/// tenure and answered after the activation. A recovery-ledger lookup is
/// evidence about the recovery, so it serves no member and bounds no damage.
fn after_activation(lookup: &Row, log: &ActivationLog, activation: &Activation) -> bool {
    lookup.kind == ActionKind::Lookup
        && !lookup.evidence.is_recovery()
        && log.tag(lookup) >= activation.tenure
        && lookup.responded > Some(activation.at)
}

/// Whether the client accepted `row`, where the history records its
/// decision.
fn admitted(row: &Row) -> bool {
    row.acceptance.is_none_or(|acceptance| acceptance.accepted)
}

/// The complete delivery of the first lookup that serves `entry`: an
/// admitted hit of its key and label after the activation whose delivery
/// completed and was admitted.
fn served_by<'r>(
    rows: &[&'r Row],
    log: &ActivationLog,
    activation: &Activation,
    entry: &Row,
) -> Option<&'r Row> {
    let hits = rows.iter().filter(|lookup| {
        after_activation(lookup, log, activation)
            && lookup.acquired_key() == entry.key()
            && lookup.outcome == Some(Outcome::Hit)
            && lookup.label == entry.label
            && admitted(lookup)
    });
    hits.flat_map(|lookup| {
        rows.iter().copied().filter(|delivery| {
            delivery.kind == ActionKind::Deliver
                && delivery.op == lookup.op
                && delivery.outcome == Some(Outcome::Complete)
                && admitted(delivery)
        })
    })
    .next()
}

/// Whether a damage row excuses unserved `entry`, as the module states, where `refused` holds the activation's
/// [`refusals`].
fn excused_by_damage(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    refused: &[&Row],
    entry: &Row,
) -> bool {
    let of_entry = |row: &Row| row.key() == entry.key() || row.acquired_key() == entry.key();
    let first = |of_key: bool| {
        rows.iter()
            .filter(|row| {
                after_activation(row, log, activation)
                    && row.outcome.is_some_and(Outcome::is_answer)
                    && (!of_key || of_entry(row))
            })
            .filter_map(|row| row.responded)
            .min()
    };
    let serving = first(true).or_else(|| first(false));
    damaged_before(rows, log, activation, entry.responded, serving, |row| {
        damages(rows, log, activation, refused, row, entry)
    })
}
