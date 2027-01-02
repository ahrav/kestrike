//! Positive preservation across host loss. [`check`](super::checker::check)
//! keeps a miss legal, so a recovery that restores its retained set and then
//! answers every lookup with a miss passes it. [`preserved`] judges the
//! stronger claim a retention witness needs: every member of an activation's
//! retained set is served, or is accounted to recorded damage: on one of its
//! own units, or on a journal block that a refusal of the activation's load
//! of the whole cut names.
//!
//! The retained set is the one [`retention`](super::retention) judges, read from
//! the same legal orders of the entry's key: an entry is a member where it is one
//! in every order that the key's rows admit and that breaks no other rule than by
//! losing an entry. A live-only entry, which that module defines, is no member.
//! An entry that the activated tenure left out is no member where an invalidation
//! of a lower tenure covers it, or one that this tenure acknowledged and that was
//! sent ahead of its activation. One that this tenure acknowledged and that was sent
//! behind its activation gives no excuse, also where it was acknowledged ahead of the
//! first lookup of the key. One that nobody answered can have taken the entry out
//! wherever it was sent. So an entry that the tenure restored nowhere is unknown where
//! such an attempt names it, `check` passes, some orders keep the entry at this
//! activation and others take it out, and no fact row settles it. Two losses
//! pass both judgments. An invalidation that the tenure acknowledged and that was sent
//! ahead of its activation accounts for an entry that the load lost by itself, also
//! where its first attempt never took hold. One that an earlier tenure acknowledged is
//! ordered below the activation, also where it was sent behind it, so it hides such a
//! loss as well: its cover can have been committed ahead of the fence, and the rows do
//! not say when. No row tells either of them from a right omission.
//! No effect of the activated tenure behind the entry's restore removes it: a
//! member that an acknowledged
//! invalidation, a publication of another label of its key, an expiry or an
//! eviction ends after its restore and before a lookup serves it stays in
//! the set unserved, and the judgment fails it unless damage excuses it. A
//! history that applies such an effect to a member serves the member first.
//! An entry that some of those orders keep and others take out is an unknown
//! exclusion: it makes the judgment inconclusive where no fact row settles it,
//! since the history records no evidence that the entry left. So is one that none of
//! them keeps where nothing but an effect that nobody answered can have taken it out,
//! by the rows of its key: another row can show that the effect took hold, and that
//! says no more of the load. An order in which a
//! capture stands ahead of every landing of its label counts only where each order
//! has such a capture, since the capture shows that its label landed.
//! Under a live cancelled or timed-out invalidation of the entry's key
//! invoked ahead of the activation, a fact row of that key and the entry's
//! label recorded ahead of the activation can decide whether the entry is a
//! member; a row with no such invalidation decides nothing here. A row decides
//! only as evidence of the load that is judged: the recovery ledger counted it
//! ([`judge_ledger`]), and the entry's capture and the activation's row stand
//! in its scope, its hypothesis or its qualified profile under one identity.
//! Of such rows the latest of each fact is read, with the fence that it was
//! read behind, the one of the first tenure activated behind the row. An exclusion
//! that names a frozen identity was read from the media, and it speaks of the first
//! load behind it alone ([`observed`]). A
//! `RecoveryExclusion` row, on either side of the invalidation, states that a
//! committed coverage page covers the entry or that the load applies a whole
//! record of its removal: the entry is no member, also where its version lies
//! outside each interval, and [`check`](super::checker::check) asks a tenure
//! that left it out for no restore of it ([`removed`]). An exclusion row that the
//! ledger did not count is evidence for nobody and certifies no omission. Yet beside
//! such an invalidation each exclusion row of the entry recorded ahead of the
//! activation, counted or not, forbids it: in the activated
//! tenure a restore of it from the activated cut fails, as does a lookup that
//! finds it there behind the activation, a hit or an expired one,
//! unless that very tenure acknowledged a live publication or replacement of its
//! key and label invoked ahead of the lookup's answer. An unanswered one stands
//! behind the capture of its label, so it did not land and explains no such
//! lookup. `check` speaks ahead of this rule: an entry that the tenure owed and
//! restored nowhere, and that a lookup or an end of the tenure shows it held, fails
//! there, as lost or as a stale refusal, unless damage accounts for it. A `Binding`
//! row states that neither holds for the invalidations invoked
//! ahead of the row: with no exclusion beside it, an entry is a member where the
//! retained set holds it in each order in which none of those of them that can take
//! hold below its fence alone covers it. Such an
//! invalidation may have landed for another version of the key. Where the key's
//! other rows admit no such order, they contradict the binding, and an entry that
//! not every order keeps is an unknown exclusion, also where none keeps it. A
//! binding that speaks of an unanswered invalidation disputes the exclusion,
//! whichever of the two was read first, and an entry that
//! at least one order keeps, or that nothing but an unanswered effect can have taken
//! out, is then
//! unknown, also where no interval holds its version. An
//! entry that
//! unknown outcomes alone remove stays inconclusive with no row that decides,
//! with a binding that leaves an unknown removal of it standing, and with an
//! exclusion that a binding disputes, where neither that restore
//! nor that lookup stands. Whoever records an exclusion has read the page behind
//! the activated tenure's fence of it or the media of a tenure that is
//! fenced. Whoever records a binding has read both: the page behind the fence
//! of the first tenure activated behind the row, and the media of every
//! tenure below that one, each fenced by then. So no write of a lost owner
//! lands behind the read; the order of the rows cannot show an invalidation
//! that was in flight at an earlier one.
//!
//! Two physical allocations under one label are not judged unless the recorder
//! tells them apart.
//!
//! A member is served when a lookup tagged
//! with the activated tenure or a later one, answered after the activation,
//! hits its label, and that lookup's delivery completes, with the client
//! accepting both wherever the history records its decision; `check` has
//! judged the delivered bytes against the label's content. An entry is one
//! member, by its key and label, however many capture rows of the cut name it:
//! the account counts it, its service and the bytes of that delivery once. A
//! member is excused when damage behind each of its capture rows excuses that
//! row: on a unit of its own, or, where the activation's load refused the whole
//! cut, on a unit that one of its `LoadRefused` rows names (the retention
//! module states that rule, [`refused_on_damage`]). A damage
//! row excuses a capture row when it names that row's row unit or its payload
//! unit, in the scope of the activation's row ([`damages`]), is
//! recorded after the capture, is tagged at or below the activated tenure,
//! and begins ahead of the activation, whose row is recorded behind the end of
//! the load. Behind the activation it excuses no member that the load left out.
//! It excuses one that the tenure restored where it names the payload unit, which
//! a delivery reads, and ends ahead of the first lookup
//! of the member's key answered at or above that tenure after the activation,
//! or the tenure's first such lookup when
//! the key was never looked up. The bound is the member's own key's first
//! lookup because damage recorded after that lookup cannot explain what it
//! answered; retention's bound for a refused load and for the loss of the whole
//! volume, the tenure's first lookup of any key, is a
//! conservative tenure-wide choice. A damage row stops excusing a member by
//! the member's own unit once a read behind the row must have read that unit
//! whole: a restore from the judged cut read the row unit, the member's own or
//! that of another entry with its row there, or a complete
//! delivery read the payload unit, and each copy that can have supplied the
//! delivery's answer stands there. That is the copy its tenure restored, unless
//! the lookup comes before the restore, and the tenure's own copy, unless the
//! lookup comes after it. The retention module states
//! the rule. A damage row that names
//! no unit states the loss of the whole volume, which a cut-naming
//! activation contradicts, so it excuses nothing. A start ahead of the
//! activation is asked of damage that names a unit, and of no row of the whole
//! volume, which retention reads. The caller records damage
//! rows from the faults it injected, so recovery's own loss report excuses
//! nothing: a `LoadRefused` row excuses no member without the damage row of
//! the unit it names.
//!
//! A lookup counts as a lookup of the member's key when the lookup asks for
//! that key, or acquires an entry of that key as a colliding candidate. Only
//! live lookups count: an answered recovery-ledger lookup serves no member and
//! sets no bound on damage of a member's own units. It does bound the damage
//! that a refusal row names ([`refused_on_damage`]).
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

use std::collections::HashSet;

use super::action::ActionKind;
use super::bounds::SEARCH_BOUND;
use super::candidates::landings;
use super::checker::{check_keeping, implied_ends, in_order};
use super::coverage::Cover;
use super::evidence::DurableFact;
use super::history::History;
use super::ids::{KeyId, Label, Ordinal, Tenure};
use super::ledger::{EXCLUSION_REVIVED, judge_ledger};
use super::obligation::Obligation;
use super::outcome::Outcome;
use super::retention::{
    captured_in, damaged_before, damages, dropped_count, refused_on_damage, scope_of, sparing,
};
use super::retention_order::Member;
use super::row::Row;
use super::tenure::{Activation, ActivationLog};
use super::verdict::{Activations, Inconclusive, Verdict, Violation};

/// The rule [`preserved`] fails when no GET of an activation served a retained member that no damage excuses.
pub(crate) const NEVER_SERVED: &str =
    "a retained entry outside every damage set was never served after host loss";

/// One activation's account: its retained set, split by what became of each
/// member, and the count of the entries that a cut its own tenure dropped
/// captured before the activation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Preserved {
    pub(crate) tenure: Tenure,
    /// The members of the retained set, each entry once by its key and label,
    /// however many capture rows of the cut name it.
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
    /// capture rows of the cut name it, as in `members`. Every captured entry
    /// counts, one that an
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
/// excused, in any activation; then `UnknownExclusion` naming the first
/// captured entry that is a member in some orders of its key alone and that no
/// fact row settles ([`observed`]), or that none keeps and nothing but an effect that
/// nobody answered can have taken out, or that is either of these where a
/// binding that speaks of the unanswered invalidation
/// disputes its exclusion, or that not every order keeps
/// where a binding counts for it, no exclusion does, and either no legal order
/// bears the binding out or the search for one stopped at its bound. The last
/// holds also where no order keeps the entry.
/// A `Restart` violation of an activation names a revived exclusion ahead of
/// an unserved member. Where the search of a key's orders stopped at its bound, an entry
/// that nothing can have taken out by the rows of its key is a member all the same, so the
/// one that is neither served nor excused fails ahead of that reason.
pub(crate) fn preserved(history: &History) -> Result<Vec<Preserved>, Verdict> {
    let (verdict, joined) = check_keeping(history);
    let spent = Inconclusive::SearchBound {
        limit: SEARCH_BOUND,
    };
    let stopped = verdict == Verdict::Inconclusive(spent);
    let (true, Some(joined)) = (stopped || matches!(verdict, Verdict::Pass(_)), joined) else {
        return Err(verdict);
    };
    let all = in_order(history.rows().iter());
    let live = all.iter().copied();
    let mut live: Vec<&Row> = live.filter(|row| !row.evidence.is_recovery()).collect();
    let ended = implied_ends(&live);
    live.extend(&ended);
    let rows = in_order(all.iter().copied().chain(&ended));
    let log = ActivationLog::of(&rows).map_err(Verdict::Inconclusive)?;
    let counted = judge_ledger(&all, &mut Activations::default()).map_err(Verdict::Violation)?;
    let mut judged = Vec::new();
    let mut unknown = None;
    for (index, activation) in log.activations().iter().enumerate() {
        let Some(cut) = activation.cut else {
            continue;
        };
        let mut members = Vec::new();
        let dropped = dropped_count(&rows, &log, activation);
        let captured = captured_in(&rows, activation, cut).into_iter();
        for entry in captured.filter(|_| dropped == 0) {
            let observed = |fact| observed(&rows, &counted, &log, activation, entry, fact);
            let speaks = |at| !unanswered(&live, entry, at).is_empty();
            let bound_by = observed(DurableFact::Binding);
            let removed_by = removed(&rows, &counted, &live, &log, activation, entry);
            let mut forbids = facts(&rows, activation, entry, DurableFact::RecoveryExclusion);
            let named = |of: &&Member| (of.activation, of.capture) == (index, entry.responded);
            let of = joined.retained_set().find(named);
            let (always, ever) = of.map_or((false, false), |of| (of.always, of.ever));
            let removal = removal_by_rows(&live, entry, activation.at);
            let doubt = (ever || removal == Removal::Unanswered).then_some(entry.op);
            if forbids.next().is_some()
                && speaks(activation.at)
                && let Some(row) = revived(&live, &log, activation, entry)
            {
                return Err(Verdict::Violation(Violation {
                    obligation: Obligation::Restart,
                    op: row.op,
                    rule: rule!(EXCLUSION_REVIVED),
                }));
            }
            if removed_by {
                if bound_by.is_some_and(|bound| speaks(bound.at)) {
                    unknown = unknown.or(doubt);
                }
            } else if always || (stopped && removal == Removal::None) {
                members.push(entry);
            } else {
                match bound_by.map(|read| bound(&rows, &live, &log, index, entry, read)) {
                    Some(Bound::Member) => members.push(entry),
                    Some(Bound::NoOrder) => unknown = unknown.or(Some(entry.op)),
                    Some(Bound::Left) | None => unknown = unknown.or(doubt),
                }
            }
        }
        let mut account = Preserved {
            tenure: activation.tenure,
            members: 0,
            served: 0,
            served_bytes: 0,
            excused: Vec::new(),
            dropped,
        };
        let mut counted = HashSet::new();
        for &entry in &members {
            // A further capture row of a counted entry is judged and counts nothing.
            let first = counted.insert((entry.key(), entry.label));
            account.members += u32::from(first);
            let named = entry.key().zip(entry.label);
            let named = named.expect("a member of a retained set names its key and label");
            if let Some(delivery) = served_by(&rows, &log, activation, entry) {
                if first {
                    account.served += 1;
                    account.served_bytes += delivery.payload.as_ref().map_or(0, Vec::len) as u64;
                }
            } else if refused_on_damage(&rows, &log, activation, entry)
                || excused_by_damage(&rows, &log, activation, (entry, &members))
            {
                if first {
                    account.excused.push(named);
                }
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
    match unknown {
        _ if stopped => Err(verdict),
        Some(op) => Err(Verdict::Inconclusive(Inconclusive::UnknownExclusion { op })),
        None => Ok(judged),
    }
}

fn among(set: &[&Row], row: &Row) -> bool {
    set.iter().any(|of| std::ptr::eq(*of, row))
}

/// What the rows of a captured entry's key say, with no order of them read, of the effects that can have taken the
/// entry out ahead of a load.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Removal {
    /// Nothing can have, and the entry's landing has no witness that would make it live-only.
    None,
    /// Nothing can have but an invalidation, a publication or a replacement that nobody answered, or an end of the
    /// entry that is open across the activation.
    Unanswered,
    /// An end of the entry or an acknowledged effect ahead of the activation can have, or its landing can be live-only.
    Answered,
}

/// The [`Removal`] of captured `entry` ahead of the load of the activation at `at`, by the `live` rows of its key: an
/// end of its label behind the capture, an invalidation that names a version of one of its publications, or a
/// publication of another label
/// that can stand behind its first one. An end counts as answered where it was answered ahead of the activation, and an
/// acknowledged invalidation where it was sent ahead of it. An invalidation that nobody answered counts wherever it was
/// sent. A refused effect counts for nothing.
fn removal_by_rows(live: &[&Row], entry: &Row, at: Ordinal) -> Removal {
    let of_key = || live.iter().copied().filter(|row| row.key() == entry.key());
    let publishes = |row: &Row| matches!(row.kind, ActionKind::Publish | ActionKind::Replace);
    let own = || of_key().filter(|row| publishes(row) && row.label == entry.label);
    let first = own().map(|row| row.interval().0).min();
    let names =
        |cover: Option<Cover>| own().any(|of| cover.is_none_or(|cover| cover.contains(of.version)));
    let ahead = |row: &Row| row.interval().0 < at.0;
    let ends = |row: &Row| {
        let end = matches!(
            row.kind,
            ActionKind::Evict | ActionKind::Expire | ActionKind::VisibilityEnded
        );
        let behind = Some(Ordinal(row.interval().1)) > entry.responded;
        end && row.label == entry.label && behind && ahead(row)
    };
    let answered = of_key().any(|row| match row.kind {
        _ if ends(row) => row.interval().1 < at.0,
        _ if row.outcome != Some(Outcome::Acknowledged) => false,
        ActionKind::Invalidate => names(row.covers) && ahead(row),
        _ => publishes(row) && row.label != entry.label && Some(row.interval().1) > first,
    });
    let unanswered = of_key().any(|row| match row.kind {
        _ if !row.pending_effect() => ends(row),
        ActionKind::Invalidate => names(row.covers),
        _ => row.label != entry.label,
    });
    let witnessed = |row: &Row| row.provider.is_some();
    if answered || own().all(witnessed) {
        Removal::Answered
    } else if unanswered {
        Removal::Unanswered
    } else if own().any(witnessed) {
        Removal::Answered
    } else {
        Removal::None
    }
}

/// The `fact` rows of captured `entry`'s key and label among `rows` that were
/// recorded ahead of `activation`.
fn facts<'r>(
    rows: &[&'r Row],
    activation: &Activation,
    entry: &Row,
    fact: DurableFact,
) -> impl Iterator<Item = &'r Row> {
    rows.iter().copied().filter(move |row| {
        row.kind == ActionKind::Persistence
            && row.records_event()
            && row.fact == Some(fact)
            && row.key() == entry.key()
            && row.label == entry.label
            && row.responded < Some(activation.at)
    })
}

/// A fact that the store and the media showed of an entry, by the place of its row
/// and the fence that it was read behind, which is the first tenure activated behind
/// the row.
#[derive(Debug, Clone, Copy)]
struct Observed {
    at: Ordinal,
    fence: Tenure,
}

/// The observation that captured `entry` was removed ahead of `activation`: an
/// exclusion of it that is evidence of the activation's load ([`observed`]), where an
/// unanswered invalidation of the key was invoked ahead of the activation too. Such an
/// entry is no member of the account, and the retention check asks a tenure that left
/// it out for no restore of it, whatever versions the invalidation names: an owner
/// removes an entry below the interval as well.
///
/// The record speaks of the one upload that its label names. It says nothing about the
/// cover of another label of the key, also where the recorder read it from a page that
/// covers that label too. And a later capture of the entry by the tenure that left it out
/// is not weighed against a record that names no frozen identity. One that names one speaks
/// of no later load ([`observed`]), so a load of that capture owes the entry.
pub(super) fn removed(
    rows: &[&Row],
    counted: &[&Row],
    live: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    entry: &Row,
) -> bool {
    let fact = DurableFact::RecoveryExclusion;
    observed(rows, counted, log, activation, entry, fact).is_some()
        && !unanswered(live, entry, activation.at).is_empty()
}

/// The latest observation of `fact` on captured `entry` that is evidence of
/// `activation`'s load: one of the rows that the recovery ledger `counted`, in the
/// scope of the entry's capture and of the activation's row.
///
/// An exclusion stays true once it is true, whatever other effect was open and on
/// whichever side of the invalidation it was read: a committed page that covers the
/// entry, or the applied removal of its frozen identity, removes it. So it counts for
/// each unanswered invalidation invoked ahead of the activation. One that names a frozen
/// identity was read from the media, and a later load applies that removal only where it
/// reads it again: it counts for the first activation behind it alone. One with none is the
/// reading of a committed page, whose cover stays, and it counts at each later activation of
/// the cut as well, also beside a later row that names an identity and counts no more. A
/// binding says of those invoked ahead of its own row
/// alone that they left the entry in place.
fn observed(
    rows: &[&Row],
    counted: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    entry: &Row,
    fact: DurableFact,
) -> Option<Observed> {
    let scope = scope_of(rows, activation);
    // Whether `row` can speak of the judged load: a removal read from the media speaks of the next load alone.
    let speaks = |row: &&Row| {
        let between = |of: &Activation| row.responded < Some(of.at) && of.at < activation.at;
        row.frozen.is_none() || !log.activations().iter().any(between)
    };
    let of_load = facts(counted, activation, entry, fact)
        .filter(|row| [entry.evidence.scope(), scope] == [row.evidence.scope(); 2])
        .filter(speaks);
    let at = of_load.filter_map(|row| row.responded).max()?;
    let fence = log.activations().iter().find(|later| later.at > at)?;
    Some(Observed {
        at,
        fence: fence.tenure,
    })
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

/// What a binding of a captured entry says of it at an activation.
enum Bound {
    /// The retained set holds the entry in each order that leaves it alone.
    Member,
    /// It does not in some such order, or the binding settles nothing.
    Left,
    /// The key's other rows admit no order that leaves the entry alone, so they
    /// contradict the binding, which no recorder's rows do, or the search of those
    /// orders stopped at its bound.
    NoOrder,
}

/// Whether the binding `read` of captured `entry` makes it a
/// member at `activation`: the retained set holds the entry in each order in
/// which none of the invalidations that the binding settles covers it. It
/// settles those invoked ahead of it that can take hold only below its fence. One
/// that may take hold there or above may have removed the entry behind the
/// read, so its row stays. A publication of another label whose own clock
/// sample cannot fit the clock of its fill's tenure lands in no order, so it
/// removed nothing and the entry stays owed.
fn bound(
    rows: &[&Row],
    live: &[&Row],
    log: &ActivationLog,
    index: usize,
    entry: &Row,
    read: Observed,
) -> Bound {
    let mut settled = unanswered(live, entry, read.at);
    settled.retain(|row| landings(live, row, log).last().copied() < Some(read.fence));
    if settled.is_empty() {
        return Bound::Left;
    }
    let known = sparing(rows, log, entry, &|row| among(&settled, row));
    let named = |of: &&Member| (of.activation, of.capture) == (index, entry.responded);
    match known.iter().find(named) {
        None => Bound::NoOrder,
        Some(of) if of.always => Bound::Member,
        Some(_) => Bound::Left,
    }
}

/// The first row of `activation`'s tenure that shows captured `entry` held
/// by the activation's load: a restore of it from the activated cut, or a
/// lookup that finds it, a hit or an expired one, unless that very tenure
/// acknowledged a live publication or replacement of its key and label
/// invoked ahead of the lookup's answer. `live` holds the history's live rows.
fn revived<'r>(
    live: &[&'r Row],
    log: &ActivationLog,
    activation: &Activation,
    entry: &Row,
) -> Option<&'r Row> {
    let supplied = |row: &Row| {
        live.iter().any(|by| {
            matches!(by.kind, ActionKind::Publish | ActionKind::Replace)
                && by.outcome == Some(Outcome::Acknowledged)
                && by.key() == entry.key()
                && by.label == entry.label
                && log.tag(by) == activation.tenure
                && by.interval().0 < row.interval().1
        })
    };
    live.iter().copied().find(|row| {
        row.acquired_key() == entry.key()
            && row.label == entry.label
            && log.tag(row) == activation.tenure
            && match (row.kind, row.outcome) {
                (ActionKind::Restore, _) => row.records_event() && row.cut == activation.cut,
                (ActionKind::Lookup, Some(Outcome::Hit | Outcome::Expired)) => !supplied(row),
                _ => false,
            }
    })
}

/// Whether `lookup` is a live lookup tagged at or above `activation`'s
/// tenure and answered after the activation. A recovery-ledger lookup is
/// evidence about the recovery, so it serves no member and bounds no damage of a member's own units.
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

/// Whether a damage row on a unit of its own excuses unserved `entry`, as the module states.
fn excused_by_damage(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    (entry, members): (&Row, &[&Row]),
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
    damaged_before(
        rows,
        log,
        activation,
        entry.responded,
        serving,
        |row, all| {
            let named = all.iter().copied().filter(|row| row.damaged_unit.is_some());
            let named: Vec<&Row> = named.collect();
            damages(rows, log, activation, row, &named, (entry, members))
        },
    )
}
