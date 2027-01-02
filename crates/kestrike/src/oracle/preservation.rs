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
//! No effect of the activated tenure behind the entry's restore removes it: a
//! member that an acknowledged
//! invalidation, a publication of another label of its key, an expiry or an
//! eviction ends after its restore and before a lookup serves it stays in
//! the set unserved, and the judgment fails it unless damage excuses it. A
//! history that applies such an effect to a member serves the member first.
//! An entry that some of those orders keep and others take out is an unknown
//! exclusion: it makes the judgment inconclusive where no fact row settles it,
//! since the history records no evidence that the entry left. Where each of those orders
//! leaves some member unserved that no damage excuses, the judgment fails all the same,
//! whichever member it is. In `B8? A1? B9? 0<A 0<B T<0 rB` the order that owes no A owes
//! the later B, and no lookup serves either. An entry that only effects of unknown outcome
//! took out is an unknown exclusion as well, also where another row proves that one of them
//! landed: an acknowledged effect or a recorded end takes an entry out for certain. The account
//! also keeps the word that it gave ahead of this judgment wherever it found an effect of
//! unknown outcome alone to take an entry out, though every order takes it out for certain now
//! ([`was_open`]). In `A1 0<A ncA x1? T<0` the collision ended A, and the cover may have done
//! nothing: the account is unknown. An order
//! in which a
//! capture stands ahead of every landing of its label counts only where each order
//! has such a capture, since the capture shows that its label landed.
//! Under a live cancelled or timed-out invalidation of the entry's key
//! invoked ahead of the activation, a fact row of that key and the entry's
//! label recorded ahead of the activation can decide whether the entry is a
//! member; a row with no such invalidation decides nothing here. A
//! `RecoveryExclusion` row, on either side of the invalidation, states that a
//! committed coverage page covers the entry or that the load applies a whole
//! record of its removal: the entry is no member, whatever binding stands
//! beside it, and in the activated tenure a restore of it from the activated
//! cut fails, as does a hit, an expired lookup or an end by expiry of it in that
//! tenure behind the activation, but for a visibility end that can report what
//! another row took out,
//! unless that very tenure acknowledged a live publication or replacement of its
//! key and label invoked ahead of that row's answer. An unanswered one stands
//! behind the capture of its label, so it did not land and explains no hit. A
//! `Binding` row states that neither holds for the invalidations invoked
//! ahead of the row: with no exclusion beside it, an entry is a member where the
//! retained set holds it in each order in which none of those of them that can take
//! hold below the first tenure activated behind that row alone newly covers it, or
//! lands ahead of it over its version, or in each of those in which one publication landed
//! it. The binding speaks of the entry whichever attempt of its label gave it, so the cut
//! counts as holding one that came behind the capture, or behind an earlier landing, as well.
//! Such an invalidation may have landed for another version of the key. Where the key's
//! other rows admit no such order, they contradict the binding, and the entry is the
//! member that the fact makes it. It is an unknown exclusion where the search of those
//! orders stops, or where only a clock sample that two tenures could hold bars the last
//! one. An entry that
//! unknown outcomes alone remove stays inconclusive with no such row, with a
//! binding that leaves an unknown removal of it standing, and with both
//! rows, the binding behind such an invalidation, where no such revival stands. Whoever
//! records an exclusion has read the page behind
//! the activated tenure's fence of it or the media of a tenure that is
//! fenced. Whoever records a binding has read both: the page behind the fence
//! of the first tenure activated behind the row, and the media of every
//! tenure below that one, each fenced by then. So no write of a lost owner
//! lands behind the read; the order of the rows cannot show an invalidation
//! that was in flight at an earlier one. A member is served when a lookup tagged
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
//! and stands behind no lookup of the member's key, or of any key when that
//! one was never looked up, answered at or above that tenure after the
//! activation. A lookup stands ahead of the damage where its
//! answer does, or where an operation of its tenure between the two says so.
//! The bound is the member's own key's
//! lookup because damage recorded after that lookup cannot explain what it
//! answered; retention's bound, a lookup of any key that the tenure answered, is a
//! conservative tenure-wide choice, and it bounds here as well a damage row
//! that excuses by a `LoadRefused` row. A damage row stops excusing a member by
//! the member's own unit once a read behind the row must have read that unit
//! whole: a restore from the judged cut read the row unit, where a capture names one, or a
//! complete delivery read the payload unit, and each copy that can have supplied the
//! delivery's answer stands there. That is the copy its tenure restored, unless
//! the lookup comes before the restore, and the tenure's own copy, unless the
//! lookup comes after it or after an end of the entry there. The retention module states
//! the rule. A damage row that names
//! no unit states the loss of the whole volume, which a cut-naming
//! activation contradicts, so it excuses nothing. The caller records damage
//! rows from the faults it injected, so recovery's own loss report excuses
//! nothing: a `LoadRefused` row excuses no member without the damage row of
//! the unit it names.
//!
//! A lookup counts as a lookup of the member's key when the lookup asks for
//! that key, or acquires an entry of that key as a colliding candidate. Only
//! live lookups count: a recovery-ledger lookup serves no member and bounds no damage of
//! the member's own units. It bounds the damage that a `LoadRefused` row names, as each
//! reply of the tenure does.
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
use super::candidates::landings;
use super::checker::{check_keeping, implied_ends, in_order};
use super::coverage::Cover;
use super::evidence::DurableFact;
use super::history::History;
use super::ids::{KeyId, Label, Ordinal, Tenure};
use super::ledger::EXCLUSION_REVIVED;
use super::obligation::Obligation;
use super::outcome::Outcome;
use super::retention::{
    Joined, captured_in, damaged_before, damages, dropped_count, refusals, reports, sparing,
};
use super::retention_order::{Member, Named};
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
/// The violation of `check`; then a `Restart` violation
/// naming the first member of a retained set that was neither served nor
/// excused, in any activation; then the same of a key whose every order leaves one so, whichever
/// it is; then the reason of a `check` that said neither; then
/// `UnknownExclusion` naming the first
/// captured entry that is a member in some orders of its key alone, that only effects of
/// unknown outcome took out, or that damage excuses in one reading of a restore alone.
/// A `Restart` violation of an activation names a revived exclusion ahead of
/// an unserved member, and an entry that a fact row settles ([`last_read`])
/// is no unknown one.
pub(crate) fn preserved(history: &History) -> Result<Vec<Preserved>, Verdict> {
    let (verdict, joined) = check_keeping(history);
    // Where the check says neither, the members of each key that stands are judged all the same:
    // one that was never served is a failure, whatever the reason is.
    let (mut unknown, joined) = match (verdict, joined) {
        (Verdict::Pass(_), Some(joined)) => (None, joined),
        (Verdict::Inconclusive(reason), Some(joined)) => (Some(reason), joined),
        (verdict, _) => return Err(verdict),
    };
    let all = in_order(history.rows().iter());
    let live = all.iter().copied();
    let mut live: Vec<&Row> = live.filter(|row| !row.evidence.is_recovery()).collect();
    let ended = implied_ends(&live);
    live.extend(&ended);
    let rows = in_order(all.iter().copied().chain(&ended));
    let log = ActivationLog::of(&rows).map_err(Verdict::Inconclusive)?;
    let mut judged = Vec::new();
    // The captures that no fact row excludes, each with its activation.
    let mut held: Vec<(usize, &Row)> = Vec::new();
    for (index, activation) in log.activations().iter().enumerate() {
        let Some(cut) = activation.cut else {
            continue;
        };
        let left = |op| Inconclusive::UnknownExclusion { op };
        let mut members = Vec::new();
        let dropped = dropped_count(&rows, &log, activation);
        let captured = captured_in(&rows, activation, cut);
        for &entry in captured.iter().filter(|_| dropped == 0) {
            let last = |fact| last_read(&rows, activation, entry, fact);
            let speaks = |at| !unanswered(&live, entry, at).is_empty();
            let read = last(DurableFact::Binding);
            let excluded = last(DurableFact::RecoveryExclusion).is_some() && speaks(activation.at);
            let named = |of: &&Member| (of.activation, of.capture) == (index, entry.responded);
            let of = joined.retained_set().find(named);
            let (always, ever) = match of {
                Some(of) => (of.always, of.ever),
                None => (unknown.is_some() && nothing_removes(&rows, entry), false),
            };
            let doubt = if always {
                None
            } else if ever {
                Some(left(entry.op))
            } else {
                match was_open((&rows, &live), &log, &captured, (index, entry)) {
                    Ok(open) => open.then_some(left(entry.op)),
                    Err(reason) => Some(reason),
                }
            };
            if !excluded {
                held.push((index, entry));
            }
            if excluded {
                let revived = revived(&rows, &live, &log, activation, entry);
                if let Some(row) = revived.map_err(Verdict::Inconclusive)? {
                    return Err(Verdict::Violation(Violation {
                        obligation: Obligation::Restart,
                        op: row.op,
                        rule: rule!(EXCLUSION_REVIVED),
                    }));
                }
                if read.is_some_and(speaks) {
                    unknown = unknown.or(doubt);
                }
            } else if always {
                members.push(entry);
            } else {
                match read.map(|read| bound(&rows, &live, &log, index, entry, read)) {
                    Some(Bound::Member) => members.push(entry),
                    Some(Bound::Unread) => unknown = unknown.or(Some(left(entry.op))),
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
        let excused = |asked| excused_by_damage(&rows, &log, activation, &refused, asked);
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
            } else if excused((entry, &members, false)) {
                if first {
                    account.excused.push(named);
                }
                // A restore can have read the damaged unit or another one. Where the damage
                // is no excuse if it read the damaged one, nothing says which word is due.
                if !excused((entry, &captured, true))
                    || restored_beside_a_cover(&rows, &live, &log, activation, entry)
                {
                    unknown = unknown.or(Some(left(entry.op)));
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
    if let Some(violation) = unserved_in_each(&rows, &log, &joined, &held) {
        return Err(Verdict::Violation(violation));
    }
    match unknown {
        Some(reason) => Err(Verdict::Inconclusive(reason)),
        None => Ok(judged),
    }
}

/// The failure of a key whose every order leaves a member unserved that no damage excuses,
/// though no one member is left in all of them. It names the first one left in the order that
/// gets furthest. `held` are the captures that can be members.
fn unserved_in_each(
    rows: &[&Row],
    log: &ActivationLog,
    joined: &Joined,
    held: &[(usize, &Row)],
) -> Option<Violation> {
    let first = |set: Vec<Named>| {
        let of_set = |of: &&(usize, &Row)| set.contains(&(of.0, of.1.responded));
        let of_order: Vec<(usize, &Row)> = held.iter().filter(of_set).copied().collect();
        of_order.iter().copied().find(|&(index, entry)| {
            let activation = &log.activations()[index];
            let beside = of_order.iter().filter(|of| of.0 == index);
            let beside: Vec<&Row> = beside.map(|of| of.1).collect();
            let refused = refusals(rows, log, activation);
            served_by(rows, log, activation, entry).is_none()
                && !excused_by_damage(rows, log, activation, &refused, (entry, &beside, false))
        })
    };
    let left = joined.kept().filter_map(|kept| {
        let firsts: Option<Vec<_>> = kept.each().into_iter().map(first).collect();
        firsts?
            .into_iter()
            .max_by_key(|&(index, entry)| (index, entry.responded))
    });
    let (_, entry) = left.min_by_key(|&(index, entry)| (index, entry.responded))?;
    Some(Violation {
        obligation: Obligation::Restart,
        op: entry.op,
        rule: rule!(NEVER_SERVED),
    })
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

/// Whether `activation`'s tenure restored `entry` while an unanswered invalidation of its
/// version was open. A restore finds no covered version, so the cover took hold behind it, or
/// nowhere, and the entry is a member in each order. The account keeps its word at unknown on
/// purpose where damage excuses it.
fn restored_beside_a_cover(
    rows: &[&Row],
    live: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    entry: &Row,
) -> bool {
    let restores = rows.iter().filter(|row| {
        row.kind == ActionKind::Restore
            && row.records_event()
            && log.tag(row) == activation.tenure
            && (row.key(), row.label) == (entry.key(), entry.label)
    });
    let of_entry = |row: &&&Row| (row.key(), row.label) == (entry.key(), entry.label);
    let publishes = |row: &&&Row| matches!(row.kind, ActionKind::Publish | ActionKind::Replace);
    let landings: Vec<&&Row> = (rows.iter().filter(of_entry).filter(publishes)).collect();
    let covers = |row: &Row| {
        let names = |cover: Cover| landings.iter().any(|of| cover.contains(of.version));
        row.covers.is_none_or(names)
    };
    restores
        .filter_map(|row| Some((row, row.responded?)))
        .any(|(restore, at)| {
            let open = |row: &&Row| row.interval().1 > restore.interval().0;
            let mut open = unanswered(live, entry, at).into_iter().filter(open);
            open.any(covers)
        })
}

/// Whether `entry`, which every order of its key takes out of the set, leaves it by an effect of
/// unknown outcome alone in the question that this account asked ahead of those orders: some
/// attempt of its label keeps it once each row without an answer is left out, and none does with
/// them. The attempts of each label that the cut captured stay, and one of its own counts wherever
/// it stands, but for the activated tenure's where an answered attempt or a landing with the
/// witness below it settles the label. With the witness on each attempt the entry was never
/// owed. Of the ends only an eviction or an expiry of the label counts that was answered between
/// the capture and the activation, and no hit counts. Where that question left the entry unknown
/// the account gives no word, on purpose, though the orders have one.
///
/// # Errors
///
/// The reason of a search that stops.
fn was_open(
    (rows, live): (&[&Row], &[&Row]),
    log: &ActivationLog,
    captured: &[&Row],
    (index, entry): (usize, &Row),
) -> Result<bool, Inconclusive> {
    let activation = &log.activations()[index];
    let of_key = |row: &Row| row.key() == entry.key();
    let own = |row: &Row| of_key(row) && row.label == entry.label;
    let publishes = |row: &Row| matches!(row.kind, ActionKind::Publish | ActionKind::Replace);
    let ends = |row: &Row| {
        matches!(
            row.kind,
            ActionKind::Evict | ActionKind::Expire | ActionKind::VisibilityEnded
        )
    };
    let took_out = |row: &&&Row| {
        let counts =
            row.kind == ActionKind::Expire || row.ends_by_expiry() || row.is_logical_eviction();
        let between = entry.responded < row.responded && row.responded < Some(activation.at);
        own(row) && counts && row.records_event() && between
    };
    let of_cut = |row: &Row| {
        let mut captured = captured.iter();
        publishes(row) && captured.any(|of| (of.key(), of.label) == (row.key(), row.label))
    };
    let pending = |row: &Row| row.pending_effect() && !of_cut(row);
    let attempted = live.iter().any(|row| own(row) && row.pending_effect());
    let asks = |row: &&&Row| pending(row) && (of_key(row) || (attempted && row.sample().is_some()));
    let attempts = || live.iter().filter(|row| own(row) && publishes(row));
    let owed = attempts().any(|row| row.provider.is_none());
    if !owed || !live.iter().any(|row| asks(&row)) || live.iter().any(|row| took_out(&row)) {
        return Ok(false);
    }
    let read = |row: &&&Row| {
        let used = row.acquired_key() == entry.key() && row.outcome != Some(Outcome::Missing);
        !(row.kind == ActionKind::Lookup && used || of_key(row) && ends(row))
    };
    let all = rows.iter().filter(read).map(|&row| {
        let clock = row.clock.filter(|_| !(of_key(row) && pending(row)));
        Row {
            clock,
            ..row.clone()
        }
    });
    let all: Vec<Row> = all.collect();
    let all: Vec<&Row> = all.iter().collect();
    let answered: Vec<&Row> = all.iter().filter(|row| !pending(row)).copied().collect();
    let held = |rows: &[&Row]| {
        let named = |of: &&Member| (of.activation, of.capture) == (index, entry.responded);
        let known = sparing(rows, log, entry, &|_| false)?;
        Ok(known.map(|known| known.iter().find(named).is_some_and(|of| of.always)))
    };
    let open =
        held(&all)? != Some(true) || restored_beside_a_cover(rows, live, log, activation, entry);
    let later = |row: &&Row| {
        let covered = |cover: &&Row| {
            let behind = cover.interval().1 > row.interval().0;
            let covers = cover.covers.map_or(behind, |of| of.contains(row.version));
            cover.kind == ActionKind::Invalidate && of_key(cover) && !pending(cover) && covers
        };
        landings(live, row, log).last() >= Some(&activation.tenure) && !live.iter().any(covered)
    };
    let settled = attempts().any(|row| {
        let witnessed =
            row.provider.is_some() && landings(live, row, log).first() < Some(&activation.tenure);
        !row.pending_effect() || witnessed
    });
    let later = !settled && attempts().any(later);
    Ok(open && (later || held(&answered)?.unwrap_or(true)))
}

/// Whether no row of `entry`'s key can have taken it out of a retained set, so that it is a
/// member in each order that the key has, also where no search read them: each publication of
/// the key is of its label and without the witness, no invalidation covers a version of them,
/// and no row ends the label.
fn nothing_removes(rows: &[&Row], entry: &Row) -> bool {
    let publishes = |row: &Row| matches!(row.kind, ActionKind::Publish | ActionKind::Replace);
    let of_key = || rows.iter().filter(|row| row.key() == entry.key());
    !of_key().any(|row| match row.kind {
        ActionKind::Publish | ActionKind::Replace => {
            row.label != entry.label || row.provider.is_some()
        }
        ActionKind::Invalidate => of_key()
            .filter(|row| publishes(row))
            .any(|landing| (row.covers).is_none_or(|cover| cover.contains(landing.version))),
        ActionKind::Evict | ActionKind::Expire | ActionKind::VisibilityEnded => {
            row.label == entry.label
        }
        _ => false,
    })
}

/// What a binding of a captured entry says of it at an activation.
enum Bound {
    /// The retained set holds the entry in each order that leaves it alone, or the key's
    /// other rows admit no such order. They contradict the binding then, which no
    /// recorder's rows do, and the fact stands.
    Member,
    /// It does not in some such order, or the binding settles nothing.
    Left,
    /// The search of those orders stopped, or only a sample that two tenures could hold
    /// bars them.
    Unread,
}

/// Whether the binding of captured `entry` recorded at `read` makes it a
/// member at `activation`: the retained set holds the entry in each order in
/// which none of the invalidations that the binding settles newly covers it or
/// lands ahead of it over its version. So it does where each of those orders holds it in
/// which one publication landed it, since the cut may have captured that one. It
/// settles those invoked ahead of it that can take hold only below the tenure
/// whose fence it was read behind, the first one activated behind it. One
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
    read: Ordinal,
) -> Bound {
    let fenced = (log.activations().iter())
        .find(|later| later.at > read)
        .map(|later| later.tenure);
    let mut settled = unanswered(live, entry, read);
    settled.retain(|row| landings(live, row, log).last().copied() < fenced);
    if settled.is_empty() {
        return Bound::Left;
    }
    let named = |of: &&Member| (of.activation, of.capture) == (index, entry.responded);
    match sparing(rows, log, entry, &|row| among(&settled, row)) {
        Err(_) => Bound::Unread,
        Ok(None) => Bound::Member,
        Ok(Some(known)) if known.iter().find(named).is_some_and(|of| of.always) => Bound::Member,
        Ok(Some(_)) => Bound::Left,
    }
}

/// The first row of `activation`'s tenure that shows captured `entry` held
/// by the activation's load: a restore of it from the activated cut, or a
/// hit, an expired lookup or an end by expiry of it, unless that very tenure
/// acknowledged a live publication or replacement of its key and label invoked
/// ahead of that row's answer. An eviction shows no hold here, since a load can
/// record its refusal of the entry as one. Nor does a visibility end that can report
/// what another row took out ([`reports`]): in some order of the key an acknowledged
/// invalidation, or an eviction or another end of it in the tenure, had taken the captured
/// landing out ahead of it. The unanswered invalidations that the exclusion speaks of do not
/// count for that.
/// An expiry and an expired lookup each find the entry, so they report nothing. `live`
/// holds the history's live rows.
fn revived<'r>(
    rows: &[&Row],
    live: &[&'r Row],
    log: &ActivationLog,
    activation: &Activation,
    entry: &Row,
) -> Result<Option<&'r Row>, Inconclusive> {
    let published = |row: &Row| {
        live.iter().any(|by| {
            matches!(by.kind, ActionKind::Publish | ActionKind::Replace)
                && by.outcome == Some(Outcome::Acknowledged)
                && by.key() == entry.key()
                && by.label == entry.label
                && log.tag(by) == activation.tenure
                && by.interval().0 < row.interval().1
        })
    };
    let mut shown = live.iter().copied().filter(|row| {
        row.acquired_key() == entry.key()
            && row.label == entry.label
            && log.tag(row) == activation.tenure
            && match (row.kind, row.outcome) {
                (ActionKind::Restore, _) => row.records_event() && row.cut == activation.cut,
                (ActionKind::Lookup, Some(Outcome::Hit | Outcome::Expired)) => !published(row),
                (ActionKind::Expire, _) => row.records_event() && !published(row),
                _ => row.ends_by_expiry() && row.records_event() && !published(row),
            }
    });
    let settled = unanswered(live, entry, activation.at);
    let settled = |row: &Row| among(&settled, row);
    shown
        .find_map(|row| match row.kind {
            ActionKind::VisibilityEnded => match reports(rows, log, entry, &settled, row) {
                Ok(true) => None,
                Ok(false) => Some(Ok(row)),
                Err(stopped) => Some(Err(stopped)),
            },
            _ => Some(Ok(row)),
        })
        .transpose()
}

/// Whether `lookup` is a live lookup tagged at or above `activation`'s
/// tenure and answered after the activation. A recovery-ledger lookup is
/// evidence about the recovery, so it serves no member and bounds no damage of the member's
/// own units.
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
/// [`refusals`]. `held` are the captures that answer for a restore, and `surely` asks whether the excuse stands also
/// where what nobody can tell speaks against it.
fn excused_by_damage(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    refused: &[&Row],
    (entry, held, surely): (&Row, &[&Row], bool),
) -> bool {
    let of_entry = |row: &Row| row.key() == entry.key() || row.acquired_key() == entry.key();
    let replied = |row: &Row| {
        after_activation(row, log, activation) && row.outcome.is_some_and(Outcome::is_answer)
    };
    let looked_up = rows.iter().any(|row| replied(row) && of_entry(row));
    let serving = |row: &Row| replied(row) && (!looked_up || of_entry(row));
    damaged_before(
        rows,
        log,
        activation,
        entry.responded,
        &serving,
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
                (entry, held, surely),
            )
        },
    )
}
