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
//! wherever it was sent, but for one that was first sent behind a miss of the key which
//! this tenure answered: the entry was gone by then. Such a request excuses no loss, and
//! where damage does, the entry is unknown beside it. So an entry that the tenure restored
//! nowhere is unknown where
//! such an attempt names it, `check` passes, some orders keep the entry at this
//! activation and others take it out, and no fact row settles it. Two losses
//! pass both judgments. An invalidation that the tenure acknowledged and that was sent
//! ahead of its activation accounts for an entry that the load lost by itself, also
//! where its first attempt never took hold. One that an earlier tenure acknowledged is
//! ordered below the activation, also where it was sent behind it, so it hides such a
//! loss as well: its cover can have been committed ahead of the fence, and the rows do
//! not say when. No row tells either of them from a right omission.
//!
//! An invalidation takes an entry out of a load by a version that it holds. The store
//! excludes version 0 of a key by any interval of the key as well. Where only such an
//! interval of an acknowledged invalidation can have taken out an entry at version 0, the
//! same rows are those of a load that lost it, so `check` gives no verdict and neither does
//! the account. Another entry that is lost or never served fails all the same. An exclusion
//! that is evidence of the load and says that a page holds the cover ([`paged`]) settles it:
//! the entry is no member.
//!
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
//! member; a row with no such invalidation decides nothing here. An exclusion decides
//! only as evidence of the load that is judged: the recovery ledger counted it
//! ([`judge_ledger`]), and the entry's capture and the activation's row stand
//! in its scope, its hypothesis or its qualified profile under one identity. One
//! that names a frozen identity was read from the media, and it speaks of the first
//! load behind it alone ([`excluded`]). A
//! `RecoveryExclusion` row, on either side of the invalidation, states that a
//! committed coverage page covers the entry or that the load applies a whole
//! record of its removal: the entry is no member. [`check`](super::checker::check) speaks
//! ahead of it and asks the omission for an invalidation that holds the entry's version, so
//! an entry that no interval holds is lost there, whatever exclusion stands beside it, unless
//! damage excuses it. An exclusion row that the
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
//! ahead of the row. The last one is read, by its key, its label and its place alone, with
//! the fence of the first tenure activated behind it. With no exclusion beside it, an
//! entry that the retained set holds once those of them that can take hold below that
//! fence alone are left out is a member ([`bound`]). Where the rows that are left do not show
//! it and the key's rows admit no order in which none of those invalidations covers the
//! entry, an entry that not every order keeps is an unknown exclusion, also where none keeps
//! it. A
//! binding that speaks of an unanswered invalidation disputes the exclusion,
//! whichever of the two was read first, and an entry that
//! at least one order keeps, or that nothing but an unanswered effect can have taken
//! out, is then
//! unknown. An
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
//! member is excused when damage excuses each of its capture rows. A damage
//! row excuses a capture row when it names that row's row unit or its payload
//! unit, or the unit that a `LoadRefused` row of the activation names (the
//! retention module states the rule, [`damages`]), is
//! recorded after the capture, is tagged at or below the activated tenure,
//! and precedes the first lookup of the member's key answered at or above
//! that tenure after the activation, or the tenure's first such lookup when
//! the key was never looked up. The bound is the member's own key's first
//! lookup because damage recorded after that lookup cannot explain what it
//! answered; retention's bound, the tenure's first lookup of any key, is a
//! conservative tenure-wide choice, and it bounds here as well a damage row
//! that excuses by a `LoadRefused` row. A damage row stops excusing a member by
//! the member's own unit once a read behind the row must have read that unit
//! whole: a restore from the judged cut read the row unit, or a complete
//! delivery read the payload unit, and each copy that can have supplied the
//! delivery's answer stands there. That is the copy its tenure restored, unless
//! the lookup comes before the restore, and the tenure's own copy, unless the
//! lookup comes after it. The retention module states
//! the rule. A damage row that names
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
use super::retention::{captured_in, damaged_before, damages, dropped_count, refusals, sparing};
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
/// fact row settles ([`excluded`], [`bound`]), or that none keeps and nothing but an effect that
/// nobody answered can have taken out, or that is either of these where a
/// binding that speaks of the unanswered invalidation
/// disputes its exclusion, or that not every order keeps
/// where a binding counts for it, no exclusion does, the rows that it leaves do not show a
/// member, and either no legal order
/// bears the binding out or the search for one stopped at its bound. The last
/// holds also where no order keeps the entry.
/// A `Restart` violation of an activation names a revived exclusion ahead of
/// an unserved member. Where the search of a key's orders stopped at its bound, or where a
/// key rests on a cover of version 0 that no row shows, an entry
/// that nothing can have taken out by the rows of its key is a member all the same, so the
/// one that is neither served nor excused fails ahead of that reason.
pub(crate) fn preserved(history: &History) -> Result<Vec<Preserved>, Verdict> {
    let (verdict, joined) = check_keeping(history);
    let spent = Inconclusive::SearchBound {
        limit: SEARCH_BOUND,
    };
    // The check left a key open: its search stopped, or a cover of version 0 that the rows do
    // not show decides it. Another entry can fail all the same.
    let open = match verdict {
        Verdict::Inconclusive(Inconclusive::UnknownExclusion { .. }) => true,
        Verdict::Inconclusive(reason) => reason == spent,
        _ => false,
    };
    let (true, Some(joined)) = (open || matches!(verdict, Verdict::Pass(_)), joined) else {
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
            let speaks = |at| !unanswered(&live, entry, at).is_empty();
            let bound_by = binding(&rows, &log, activation, entry);
            let removed_by =
                speaks(activation.at) && excluded(&rows, &counted, &log, activation, entry);
            let mut forbids = facts(&rows, activation, entry, DurableFact::RecoveryExclusion);
            let named = |of: &&Member| (of.activation, of.capture) == (index, entry.responded);
            let of = joined.retained_set().find(named);
            let (always, ever) = of.map_or((false, false), |of| (of.always, of.ever));
            let removal = removal_by_rows(&live, &log, activation, entry, None);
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
            } else if always || (open && removal == Removal::None) {
                members.push(entry);
            } else {
                let at = (index, activation);
                match bound_by.map(|read| bound(&rows, &live, &log, at, entry, read)) {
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
        let refused = refusals(&rows, &log, activation);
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
            } else if excused_by_damage(&rows, &log, activation, &refused, (entry, &members)) {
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
        _ if open => Err(verdict),
        Some(op) => Err(Verdict::Inconclusive(Inconclusive::UnknownExclusion { op })),
        None => Ok(judged),
    }
}

fn among(set: &[&Row], row: &Row) -> bool {
    set.iter().any(|of| std::ptr::eq(*of, row))
}

fn publishes(row: &Row) -> bool {
    matches!(row.kind, ActionKind::Publish | ActionKind::Replace)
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
    /// An end of the entry or an acknowledged effect can have, or its landing can be live-only.
    Answered,
}

/// The [`Removal`] of captured `entry` ahead of `activation`'s load, by the `live` rows of its key,
/// where `upload` landed it, or any publication of its label where that is `None`: an
/// end of its label behind the capture, an invalidation that covers a version of one of those publications, or a
/// publication of another label
/// that can stand behind the first of them. An end counts as answered where it was answered ahead of the activation, and an
/// acknowledged invalidation where it was sent ahead of it or a lower tenure took it. An invalidation that nobody
/// answered counts wherever it was
/// sent, and for a version that it holds by its number alone. A refused effect counts for nothing.
fn removal_by_rows(
    live: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    entry: &Row,
    upload: Option<&Row>,
) -> Removal {
    let at = activation.at;
    let of_key = || live.iter().copied().filter(|row| row.key() == entry.key());
    let own = || {
        let own = of_key().filter(|row| publishes(row) && row.label == entry.label);
        own.filter(|row| upload.is_none_or(|upload| std::ptr::eq(upload, *row)))
    };
    let first = own().map(|row| row.interval().0).min();
    let covers = |cover: Option<Cover>, by: fn(Cover, Option<u64>) -> bool| {
        own().any(|of| cover.is_none_or(|cover| by(cover, of.version)))
    };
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
        ActionKind::Invalidate => covers(row.covers, Cover::contains) && ahead(row),
        _ => publishes(row) && row.label != entry.label && Some(row.interval().1) > first,
    });
    let unanswered = of_key().any(|row| match row.kind {
        _ if !row.pending_effect() => ends(row),
        ActionKind::Invalidate => covers(row.covers, Cover::names),
        _ => row.label != entry.label && (upload.is_none() || Some(row.interval().1) > first),
    });
    let witnessed = |row: &Row| row.provider.is_some();
    // The orders put one of a lower tenure below the load, also where its row stands behind it.
    let late = |row: &Row| {
        row.kind == ActionKind::Invalidate
            && row.outcome == Some(Outcome::Acknowledged)
            && log.tag(row) < activation.tenure
            && covers(row.covers, Cover::contains)
    };
    if answered || own().all(witnessed) {
        Removal::Answered
    } else if unanswered {
        Removal::Unanswered
    } else if own().any(witnessed) || of_key().any(late) {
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

/// A binding of an entry, by the place of its row and the fence that it was read behind,
/// which is the first tenure activated behind the row.
#[derive(Debug, Clone, Copy)]
struct Observed {
    at: Ordinal,
    fence: Tenure,
}

/// The last binding of captured `entry`'s key and label ahead of `activation`. The row is
/// taken by its key, its label and its place: this holds neither its hypothesis and device
/// profile nor whether the recovery ledger would count it. It says of the invalidations
/// invoked ahead of its own row alone that they left the entry in place.
fn binding(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    entry: &Row,
) -> Option<Observed> {
    let read = facts(rows, activation, entry, DurableFact::Binding);
    let at = read.filter_map(|row| row.responded).max()?;
    let fence = log.activations().iter().find(|later| later.at > at)?;
    Some(Observed {
        at,
        fence: fence.tenure,
    })
}

/// The exclusions of captured `entry` that are evidence of `activation`'s load: the rows
/// that the recovery ledger `counted`, in the scope of the entry's capture and of the
/// activation's row.
fn exclusions<'r>(
    rows: &[&Row],
    counted: &[&'r Row],
    activation: &Activation,
    entry: &Row,
) -> Vec<&'r Row> {
    let activated =
        |row: &&&Row| row.kind == ActionKind::Restart && row.responded == Some(activation.at);
    let Some(scope) = rows.iter().find(activated).map(|row| row.evidence.scope()) else {
        return Vec::new();
    };
    let read = facts(counted, activation, entry, DurableFact::RecoveryExclusion);
    let of_load = read.filter(|row| [entry.evidence.scope(), scope] == [row.evidence.scope(); 2]);
    of_load.collect()
}

/// Whether an exclusion that is evidence of `activation`'s load says that captured `entry`
/// was removed ahead of it. Beside an unanswered invalidation of the key that was invoked
/// ahead of the activation too, such an entry is no member of the account. The retention
/// check reads no such row: it asks an omission for an invalidation that holds the entry's
/// version.
///
/// An exclusion stays true once it is true, whatever other effect was open and on
/// whichever side of the invalidation it was read: a committed page that covers the
/// entry, or the applied removal of its frozen identity, removes it. So it counts for
/// each unanswered invalidation invoked ahead of the activation. One that names a frozen
/// identity was read from the media, and a later load applies that removal only where it
/// reads it again: it counts for the first activation behind it alone. One with none is the
/// reading of a committed page, whose cover stays, and it counts at each later activation of
/// the cut as well, also beside a later row that names an identity and counts no more.
///
/// The record speaks of the one upload that its label names. It says nothing about the
/// cover of another label of the key, also where the recorder read it from a page that
/// covers that label too. And a later capture of the entry by the tenure that left it out
/// is not weighed against a record that names no frozen identity. One that names one speaks
/// of no later load, so a load of that capture owes the entry.
fn excluded(
    rows: &[&Row],
    counted: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    entry: &Row,
) -> bool {
    exclusions(rows, counted, activation, entry)
        .iter()
        .any(|row| {
            let between = |of: &Activation| row.responded < Some(of.at) && of.at < activation.at;
            row.frozen.is_none() || !log.activations().iter().any(between)
        })
}

/// Whether an exclusion that is evidence of `activation`'s load says that a page holds the
/// cover of captured `entry`: one with no frozen identity.
pub(super) fn paged(rows: &[&Row], counted: &[&Row], activation: &Activation, entry: &Row) -> bool {
    let mut read = exclusions(rows, counted, activation, entry).into_iter();
    read.any(|row| row.frozen.is_none())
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

/// The publications that can have landed captured `entry`, each with its tenure: the
/// acknowledged one of its label, which has every other refused, and with none each one that
/// nobody answered and that can land.
fn uploads<'r>(live: &[&'r Row], log: &ActivationLog, entry: &Row) -> Vec<(&'r Row, Tenure)> {
    let own = live
        .iter()
        .copied()
        .filter(|row| publishes(row) && row.key() == entry.key() && row.label == entry.label);
    let acknowledged = |row: &&Row| row.outcome == Some(Outcome::Acknowledged);
    if let Some(row) = own.clone().find(acknowledged) {
        return vec![(row, log.tag(row))];
    }
    own.filter_map(|row| Some((row, *landings(live, row, log).first()?)))
        .collect()
}

/// What a binding of a captured entry makes of it at an activation.
enum Bound {
    /// The entry is a member.
    Member,
    /// The binding settles nothing, or some order takes the entry out all the same.
    Left,
    /// The key's other rows admit no order that leaves the entry alone, so they
    /// contradict the binding, which no recorder's rows do, or the search of those
    /// orders stopped at its bound.
    NoOrder,
}

/// Whether the binding `read` of captured `entry` makes it a
/// member at `activation`: the retained set holds the entry once the
/// invalidations that the binding settles are left out. It
/// settles those invoked ahead of it that can take hold only below its fence. One
/// that may take hold there or above may have removed the entry behind the
/// read, so its row stays. The rows that are left show it by themselves where one of the
/// [`uploads`] of the entry stands that none of them can have taken out: one with no witness,
/// and one of a lower tenure where an upload below the activation has the witness. The orders
/// of the key show it
/// where each one in which none of the settled invalidations covers the entry holds it: a
/// publication of another label whose own clock
/// sample cannot fit the clock of its fill's tenure lands in none, so it
/// removed nothing and the entry stays owed.
fn bound(
    rows: &[&Row],
    live: &[&Row],
    log: &ActivationLog,
    (index, activation): (usize, &Activation),
    entry: &Row,
    read: Observed,
) -> Bound {
    let mut settled = unanswered(live, entry, read.at);
    settled.retain(|row| landings(live, row, log).last().copied() < Some(read.fence));
    if settled.is_empty() {
        return Bound::Left;
    }
    let others = live.iter().copied().filter(|row| !among(&settled, row));
    let others: Vec<&Row> = others.collect();
    let uploads = uploads(live, log, entry);
    let below = |of: &&(&Row, Tenure)| of.1 < activation.tenure;
    let witnessed = uploads
        .iter()
        .filter(below)
        .any(|of| of.0.provider.is_some());
    let stands = |of: &(&Row, Tenure)| {
        let removal = removal_by_rows(&others, log, activation, entry, Some(of.0));
        (!witnessed || below(&of)) && removal == Removal::None
    };
    if uploads.iter().any(stands) {
        return Bound::Member;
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
            damages(
                rows,
                log,
                activation,
                refused,
                row,
                &named,
                (entry, members),
            )
        },
    )
}
