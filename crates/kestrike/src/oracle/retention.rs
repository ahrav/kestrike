//! Retained sets across host loss. An activation that names a cut recovers
//! the entries that cut captured before it. A captured entry leaves the
//! retained set when the history places, below the activated tenure, an
//! acknowledged invalidation that covers it or an acknowledged publication
//! of another label of its key that takes effect after the entry's, at any
//! response ordinal, or a recorded expiry or logical eviction of it after
//! its capture and before the activation. An
//! invalidation the activated tenure linearizes before it restores the
//! entry, or anywhere in that tenure when it never restores it, also
//! removes it. An entry such an invalidation or publication
//! leaves in only some legal orders, or that a cancelled or timed-out one
//! that may still land may cover or supersede, is optional. Every required
//! entry is restored in the activated tenure from that cut unless a damage
//! row recorded before the tenure's first answered lookup names one of its units, the
//! whole volume, or a journal block that a refusal of the tenure's load of the
//! cut names ([`refusals`]); an eviction of it recorded in that tenure before any
//! restore is a stale refusal standing in for a recorded eviction. A restore
//! needs its entry captured in the cut it names, whether or not that cut
//! recorded any capture or a cut record names it; the key model judges its
//! coverage. Effects are judged from live rows, as the key search reads
//! them. A cancelled or
//! timed-out publication excuses an entry only when it can land: in its
//! fill's segment, among the segments whose close and deadline evidence
//! leave the publication's landing open, and with acknowledgments of its
//! label restricted to that publication. A covering invalidation that real
//! time or a clock sample orders between the fill and the landing closes
//! the publication's landing. Inside one
//! segment a publication supersedes the entry only when real time and that
//! segment's monotonic clock let it take effect after the entry's. An
//! invalidation excuses an entry only in a segment where no hit, expired
//! lookup, restore, expiry or eviction of a label it would cover, in a later
//! tenure or after its landing window in that segment, forces its
//! omission. An
//! invalidation in the activated tenure counts
//! before the entry's first restore there, or anywhere in that tenure when
//! it never restores the entry.
//! A cut record before an activation records that the activated cut
//! exists, whatever entries it holds: the activation's retained set is what
//! that cut captured, which may be nothing. A cut record is no capture: it
//! names no entry, so a cold start after cut records alone replaces no
//! retained cut.
//! After a capture, `judge_cold_start` rejects an activation that names no cut or names a cut with neither a matching capture nor a prior cut record, even when every later lookup misses. Whole-volume damage recorded at or below the activation's tenure, after the latest capture before the activation and before the first lookup the activation's tenure answers, admits either case. For an activation that names no cut, [`behind_drop`] can also admit the cold start.
//! Each judged
//! required entry activates the restart obligation. A row whose outcome
//! carries no information records no removal, restore, capture, cut, damage
//! or activation. A damage row naming one of an entry's units stops
//! excusing the entry once a read behind the row must have read that unit
//! whole. Where the row unit and the payload unit bear one number, a read of
//! either does. A restore of the entry reads the row unit. It counts where it
//! names the judged cut and began behind the row, where it answered before the
//! judged activation or belongs to its tenure, and where the captures of the
//! entry by that cut ahead of
//! the restoring tenure's activation name the damaged row unit. A complete
//! delivery before the judged activation reads the payload unit. It counts
//! where its lookup comes behind the row and each copy that can have
//! supplied the answer stands on the damaged payload unit ([`damages`]). A row
//! naming the whole volume is never retired.
//! No restore row and no delivery row names a unit, so the captures alone
//! tell which unit either read. A row unit is a unit of its cut's checkpoint:
//! a restore from another cut read another unit, whatever its number. A cut
//! that captured the entry on two units leaves open which of them was read.
//! Of two row units or more the restore read one, so the captures are judged
//! together: it retires nothing where it may have read one whose captures
//! all stay excused. Of two payload units a delivery retires nothing.
//!
//! A captured entry is live-only at an activation when one publication or
//! more of its key and label may take hold below the activated tenure and
//! each of them carries the script's provider witness
//! ([`UntrustedReading`](super::ids::UntrustedReading)): the provider the
//! script gave the publishing tenure read untrusted there, so the
//! publication stored no portable expiry and no load can honor its
//! deadline. Such an entry is outside that activation's retained set, so its
//! omission passes, and a restore of it in the activated tenure from the
//! activated cut fails.
//!
//! A publication of the label that may take hold below the activated tenure
//! without the witness may be the one the cut captured, so it keeps the
//! entry under the rules above, which require it unless an effect removes
//! it. The witness and the removal are read on the same publication: one
//! with the witness keeps no entry required, and an entry is live-only as
//! well where each publication without the witness is covered in every
//! legal order by an acknowledged invalidation below the activated tenure,
//! one invalidation or several: the restore's origin can then only be a
//! publication with the witness, whatever later removes the entry, so its
//! omission is right and a restore of it wrong
//! whichever of them the cut captured
//! (`Retained::WitnessOnTheUncoveredLanding`). An effect that only may have
//! removed the entry under a publication without the witness excuses its
//! omission and leaves a restore of it standing, since that publication may
//! be the restore's origin. A hit or an expired lookup in the activated
//! tenure of a live-only entry's key and label fails as a restore of it
//! when no publication of them that may take hold in the activated tenure
//! was invoked before the lookup's response: only the cut's member
//! explains the answer, whether or not a restore row records it
//! (`Retained::LiveOnlyRead`). A publication that takes hold above the
//! activated tenure supplies no answer of that tenure.
//!
//! A publication that takes hold in the activated tenure or above it is not
//! the one that cut captured, so it counts on neither side: its witness
//! makes no entry live-only, and beside a witnessed publication below the
//! activated tenure it keeps no entry required and lets no restore of one
//! stand. Two shapes follow. A witnessed publication that takes hold in the
//! activated tenure excuses no entry the cut captured from an unwitnessed
//! publication below it; the retained-set table registers this shape as
//! `Retained::WitnessOnALaterPublication`. A cancelled or timed-out
//! publication without the witness that may take hold in the activated
//! tenure keeps no entry required whose publications below it, one or more,
//! each carry the witness, which the table registers as
//! `Retained::WitnessBelowALaterLanding`, and lets no restore stand of an
//! entry that is live-only beside a covered publication without the
//! witness (`Retained::WitnessOnTheUncoveredLandingBelowALaterLanding`).
//! The class reads every publication of the key and label that may take
//! hold below the activated tenure, one invoked behind the capture among
//! them, as the rules above read each removing effect below that tenure, so
//! one cut can read differently at two activations.
//!
//! [`segments`] decides which publications may take hold. For a cancelled
//! or timed-out one it reads the fill's segment, the landings, an
//! acknowledged invalidation that revoked the fill and an acknowledged
//! publication of the label. It reads a completed hit's clock sample as a
//! bound on the landings and never as proof that the hit's label already
//! landed. One shape is judged wrongly for that, and no row registers it: a
//! pending publication that carries the witness, a completed hit of its
//! label, and a later pending retry of the same key and label with no
//! witness, invoked behind that hit, both attempts below the activated
//! tenure and ahead of the capture. The hit proves that the witnessed
//! publication landed, so the retry can only be refused, yet it counts as
//! one that may take hold: the entry's omission fails by the loss text, and
//! a restore of it passes, which is a wrong pass. An
//! acknowledged publication of the label refuses every cancelled or
//! timed-out publication of it, in whichever tenure. Beside
//! one in the activated tenure or above it, a cancelled or timed-out
//! publication below it may not take hold, so the entry is judged by the
//! rules above alone, whether or not the publication below carries the
//! witness. An entry none of whose publications below the activated tenure
//! carries the witness is judged by the rules above alone, over every
//! publication that may take hold.
//!
//! What the class leaves. Beside the shape of [`segments`] above, the check
//! judges eight shapes wrongly, and no row of the retained-set table
//! registers any of them. Each arises only in a history that records a
//! witness.
//!
//! - A timed-out invalidation that another recorded observation proves
//!   landed, such as an early visibility end of another label, covers a
//!   publication without the witness in every legal order, yet it is read
//!   as one that may not have taken hold: a restore whose one origin is the
//!   witnessed publication passes, a wrong pass.
//! - An acknowledged invalidation that the activated tenure records ahead
//!   of its restore covers a publication without the witness as surely as
//!   one below that tenure, yet only one below it counts: the restore, or a
//!   hit with no restore row, passes, a wrong pass.
//! - An unversioned acknowledged invalidation that overlaps a publication
//!   without the witness whose fill was acknowledged before the
//!   invalidation was invoked covers the label or revokes the fill, so that
//!   publication is no restore's origin, yet it counts as covered only
//!   where it precedes the invalidation in every legal order: the restore
//!   passes, a wrong pass.
//! - A retry without the witness whose own clock sample cannot fit the
//!   clock of its fill's tenure still counts as a publication that may take
//!   hold: the entry's omission fails by the loss text, a wrong failure,
//!   and a restore of it passes, a wrong pass.
//! - Where a hit of the label follows a timed-out invalidation of the
//!   publication without the witness, the witnessed publication may explain
//!   that hit, and the other one is read as possibly removed in an order
//!   that exists only if it never landed: the omission of a required entry
//!   passes, a wrong pass.
//! - A publication of the activated tenure invoked before a hit's response
//!   excuses the hit even
//!   where it could not have supplied it, because its deadline had passed
//!   at the hit's sample, the tenure's clock orders it behind the hit, or an
//!   invalidation covered it ahead of the hit: a hit that only the
//!   live-only member explains passes, a wrong pass.
//! - A recorded expiry of a live-only entry's label in the activated
//!   tenure shows that the tenure held the member, yet only a hit or an
//!   expired lookup is read as a restore: with no restore row and no such
//!   lookup the history passes, a wrong pass. A recorded eviction of the
//!   label there passes the same way, and it is a wrong pass as well behind
//!   the tenure's first restore from the cut. Ahead of that restore, or
//!   where the tenure restores nothing from the cut, the rules above read
//!   an eviction of a required entry as a refusal at recovery, and whether
//!   the pass is wrong there is open: read as that refusal, the row records
//!   the omission the class asks for, and the pass is right; read as the
//!   eviction of a member the load installed, it shows that the tenure held
//!   the member, and the pass is wrong.
//! - [`excluded_by_unknown`] drops each cancelled or timed-out row whole,
//!   its clock sample with it, and classes the entry again on what remains.
//!   A dropped sample can be the one that ruled out a witnessed publication,
//!   so the reduced view can read as live-only an entry that the full
//!   history leaves out for an uncertain removal alone: the preservation
//!   account then succeeds where an unknown exclusion is due.
//!
//! [`dropped_by`] counts a `Dropped` row that records its event as the drop of an activation's cut when the row carries that activation's tenure and cut, a `load_cause` of `LoadCause::Saved` or `LoadCause::Limit`, and a response ordinal after that activation and before the next activation, if there is one.
//! [`dropped_by`] returns `None` for an activation whose tenure used its cut ([`uses_cut`]) by a row that carries information: a restore from the activation's cut, a live lookup, eviction, expiry, visibility end, publication, replacement or invalidation, or an acknowledged live fill.
//! The retained set of an activation whose drop [`dropped_by`] counts is empty ([`retained_set`]): the drop releases that activation's tenure from restoring the dropped cut's entries.
//! [`dropped_count`] gives the number of entries that cut captured before the activation, each key and label once however many capture rows of the cut name it, and 0 for an activation whose tenure did not drop its cut. A capture of the cut recorded after the activation does not count, though [`revived`] reads the dropped cut's entries up to the drop.
//! [`behind_drop`] admits a cold start naming no cut when [`dropped_by`] counts a drop for the latest earlier activation naming a cut.
//! A recorded capture or cut record ends that admission if its response ordinal falls strictly between the drop ordinal and the judged cold start's activation ordinal.
//! [`judge_retention`] fails an activation with "host loss activated a cut no capture recorded" when the activation names a cut that [`dropped_by`] counts as dropped for an earlier activation.
//!
//! A `LoadRefused` row records that a tenure's load of the cut refused whole on a damaged journal history, and names
//! the device unit of one journal block that the load read. It excuses no entry by itself: a damage row that names
//! the unit does, behind the entry's capture, ahead of the tenure's first answered lookup and of the activation's
//! first refusal row, with which the load had ended, and at or below the tenure. It excuses each member of that
//! activation's retained set while the tenure made no use of the cut, and a refusal row counts between its activation
//! and the next one alone ([`refusals`]).
//! No restore retires a damage row here: the row's writer names a block only for damage recorded behind the cut's
//! record and the last restore from the cut. The rows do not tell which block failed the load's checks, so the pair
//! accounts for the refusal and proves no cause. The members stay in the retained set and the cut stays
//! live, so a later activation of the cut owes its restores. A refusal with no damage row on its unit excuses nothing,
//! and damage on a unit that no refusal names excuses only the entries on that unit.

use super::action::ActionKind;
use super::bounds::{SEARCH_BOUND, SearchBudget};
use super::candidates::{
    ConstraintsOf, Derived, Start, constraints, key_ops, landings, placements,
};
use super::coverage::Cover;
use super::history::History;
use super::ids::{ClockSample, CutId, KeyId, OpId, Ordinal, Tenure};
use super::key_model::expired;
use super::ledger::EXCLUSION_REVIVED;
use super::obligation::Obligation;
use super::outcome::{LoadCause, Outcome, VisibilityCause};
use super::row::Row;
use super::tenure::{Activation, ActivationLog, Place};
use super::verdict::{Activations, Inconclusive, RuleText, Violation};

const fn fail(op: OpId, rule: RuleText) -> Violation {
    Violation {
        obligation: Obligation::Restart,
        op,
        rule,
    }
}

/// The lowest and highest segments effect `row` may take hold in, or
/// `None` when no legal order lets it take hold. An acknowledged effect
/// takes hold in its own segment. A cancelled or timed-out publication
/// lands only in its fill's segment, among its landings, while that fill is
/// unrevoked; an acknowledged publication causes every other publication
/// with the same label to be refused. A cancelled or timed-out invalidation
/// lands wherever no hit, expired lookup, restore, expiry or eviction of a
/// label it would cover forces its omission, and where an acknowledged
/// publication came from a fill its landing leaves unrevoked. `rows` holds
/// live rows alone.
pub(super) fn segments(rows: &[&Row], row: &Row, log: &ActivationLog) -> Option<(Tenure, Tenure)> {
    if row.outcome == Some(Outcome::Acknowledged) {
        let own = log.domain(row);
        return Some((own, own));
    }
    let landings = landings(rows, row, log);
    if row.kind == ActionKind::Invalidate {
        let open = open_landings(rows, row, log, None);
        return Some((*open.iter().min()?, *open.iter().max()?));
    }
    let fill = rows
        .iter()
        .find(|fill| fill.kind == ActionKind::Fill && fill.op == row.op)?;
    let filled_in = log.tag(fill);
    let revoked = rows.iter().any(|invalidation| {
        invalidation.kind == ActionKind::Invalidate
            && invalidation.outcome == Some(Outcome::Acknowledged)
            && invalidation.key() == row.key()
            && log.tag(invalidation) == filled_in
            && invalidation
                .covers
                .unwrap_or(Cover::All)
                .contains(row.version)
            && fill.responded < invalidation.invoked
            && precedes(rows, invalidation, row, filled_in, log)
    });
    let duplicated = rows.iter().any(|other| {
        matches!(other.kind, ActionKind::Publish | ActionKind::Replace)
            && other.outcome == Some(Outcome::Acknowledged)
            && other.op != row.op
            && other.key() == row.key()
            && other.label == row.label
    });
    (landings.contains(&filled_in) && !revoked && !duplicated).then_some((filled_in, filled_in))
}

/// Whether every legal order places `first` before `last` when both take
/// effect in `segment`: real time or the segment's clock orders them
/// directly, or orders each around one operation of that clock domain.
fn precedes(rows: &[&Row], first: &Row, last: &Row, segment: Tenure, log: &ActivationLog) -> bool {
    let by_time = |a: &Row, b: &Row| a.interval().1 < b.interval().0;
    let by_clock = |a: &Row, b: &Row| a.sample().zip(b.sample()).is_some_and(|(a, b)| a < b);
    by_time(first, last)
        || by_clock(first, last)
        || rows.iter().any(|between| {
            log.clock_domain(between) == Some(segment)
                && (by_time(first, between) || by_clock(first, between))
                && (by_time(between, last) || by_clock(between, last))
        })
}

/// The landings of cancelled or timed-out invalidation `row` that no later
/// use forces it to omit, with `covered`, and every publication of its
/// segment that precedes `covered`, counted among the publications it
/// covers. An acknowledged publication of a covered version whose fill the
/// landing would revoke closes that landing as well.
fn open_landings(
    rows: &[&Row],
    row: &Row,
    log: &ActivationLog,
    covered: Option<&Row>,
) -> Vec<Tenure> {
    let revokes = |segment: Tenure| {
        rows.iter().any(|publication| {
            matches!(publication.kind, ActionKind::Publish | ActionKind::Replace)
                && publication.outcome == Some(Outcome::Acknowledged)
                && would_revoke(rows, row, publication, segment, log)
        })
    };
    landings(rows, row, log)
        .into_iter()
        .filter(|&segment| !revokes(segment) && !omission_forced(rows, row, segment, log, covered))
        .collect()
}

/// Whether invalidation `row`, landing in `segment`, revokes the fill
/// `publication` came from: the publication is of `row`'s key and a version
/// `row` covers, its fill is tagged `segment` and responded before `row` was
/// invoked, and `row` takes effect before `publication` in every legal
/// order.
fn would_revoke(
    rows: &[&Row],
    row: &Row,
    publication: &Row,
    segment: Tenure,
    log: &ActivationLog,
) -> bool {
    publication.key() == row.key()
        && row
            .covers
            .unwrap_or(Cover::All)
            .contains(publication.version)
        && rows.iter().any(|fill| {
            fill.kind == ActionKind::Fill
                && fill.op == publication.op
                && log.tag(fill) == segment
                && fill.responded < row.invoked
        })
        && precedes(rows, row, publication, segment, log)
}

fn selects_published(used: &Row, key: Option<KeyId>) -> bool {
    let reads = used.kind == ActionKind::Lookup
        && matches!(used.outcome, Some(Outcome::Hit | Outcome::Expired))
        && used.acquired_key() == key;
    let recorded = matches!(
        used.kind,
        ActionKind::Restore | ActionKind::Expire | ActionKind::Evict
    ) && used.records_event()
        && used.key() == key;
    reads || recorded
}

/// A hit or expired lookup, recorded restore, or recorded expiry or
/// eviction of a label with a publication that may take hold, covered by
/// invalidation `row`, rules out `row` taking effect in `segment` when the
/// use belongs to a later tenure, which coverage survives into, or starts
/// in `segment` after `row`'s landing window ends: each selects its label
/// uncovered. With `covered`, the use rules out `row` covering `covered`
/// in `segment`, where every publication of the segment before `covered`
/// counts as covered.
fn omission_forced(
    rows: &[&Row],
    row: &Row,
    segment: Tenure,
    log: &ActivationLog,
    covered: Option<&Row>,
) -> bool {
    let ended = row.interval().1;
    let covered_in = covered
        .map(|covered| segments(rows, covered, log).map_or(log.domain(covered), |(low, _)| low));
    rows.iter().any(|used| {
        if !selects_published(used, row.key()) {
            return false;
        }
        let used_in = log.tag(used);
        let later = used_in > segment || (used_in == segment && ended < used.interval().0);
        if !later {
            return false;
        }
        let mut explaining = rows
            .iter()
            .filter(|publication| {
                matches!(publication.kind, ActionKind::Publish | ActionKind::Replace)
                    && publication.key() == row.key()
                    && publication.label == used.label
            })
            .filter_map(|publication| Some((publication, segments(rows, publication, log)?)))
            .filter(|(publication, (low, _))| {
                *low < used_in || (*low == used_in && publication.interval().0 < used.interval().1)
            })
            .peekable();
        explaining.peek().is_some()
            && explaining.all(|(publication, (_, high))| match row.covers {
                Some(cover) => cover.contains(publication.version),
                None => {
                    covered.is_some_and(|covered| {
                        std::ptr::eq(covered, *publication)
                            || (high == segment
                                && covered_in == Some(segment)
                                && precedes(rows, publication, covered, segment, log))
                    }) || high < segment
                        || (high == segment && precedes(rows, publication, row, segment, log))
                        || would_revoke(rows, row, publication, segment, log)
                }
            })
    })
}

/// Whether `row` may take effect after `published` in some legal order
/// when `row` takes effect in `segment`. Tenure order decides across
/// segments; inside one, `row` follows `published` unless real time or the
/// segment's clock places `row` first.
fn after_in(
    rows: &[&Row],
    row: &Row,
    published: &Row,
    segment: Tenure,
    log: &ActivationLog,
) -> bool {
    let publishing = segments(rows, published, log).map_or(log.domain(published), |(low, _)| low);
    if segment != publishing {
        return segment > publishing;
    }
    !precedes(rows, row, published, segment, log)
}

/// Whether `row` may take effect after `published` in some legal order, in
/// the highest segment `row` may take hold in.
fn after(rows: &[&Row], row: &Row, published: &Row, log: &ActivationLog) -> bool {
    segments(rows, row, log)
        .is_some_and(|(_, highest)| after_in(rows, row, published, highest, log))
}

/// Whether invalidation `row` removes the entry `published` published from
/// the retained set of `tenure`'s activation: in some landing later uses
/// leave open with that entry covered, `row` lands below `tenure`, or in
/// it before `first_restore`, and covers the entry there. An interval
/// covers the versions it contains; an unversioned invalidation covers the
/// labels present when it takes effect.
fn invalidated(
    rows: &[&Row],
    row: &Row,
    published: &Row,
    tenure: Tenure,
    first_restore: Option<Ordinal>,
    log: &ActivationLog,
) -> bool {
    let landings = if row.outcome == Some(Outcome::Acknowledged) {
        let own = log.domain(row);
        (!omission_forced(rows, row, own, log, Some(published)))
            .then_some(own)
            .into_iter()
            .collect()
    } else {
        open_landings(rows, row, log, Some(published))
    };
    landings.into_iter().any(|segment| {
        let placed = segment < tenure
            || (segment == tenure && first_restore.is_none_or(|first| row.interval().0 < first.0));
        placed
            && match row.covers {
                Some(cover) => cover.contains(published.version),
                None => after_in(rows, row, published, segment, log),
            }
    })
}

/// What an activated tenure owes an entry its cut captured ([`owed`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owed {
    /// A restore, unless a damage row excuses the entry: the entry is in
    /// the activation's retained set.
    Restore,
    /// Nothing: the retained set neither requires a restore of the entry
    /// nor forbids one. The key model still judges a restore, and fails one
    /// of a version that an acknowledged invalidation covers.
    Nothing,
    /// An omission: the entry is live-only, and a restore of it fails.
    Omission,
}

/// Whether invalidation `row` covers the entry `published` published in
/// every legal order, so that no restore in `tenure` of the entry of that
/// publication stands: `row` is acknowledged below `tenure`, no later use
/// forces its omission, and its interval contains the entry's version or,
/// unversioned, it follows `published` in every legal order.
fn covers_in_every_order(
    rows: &[&Row],
    row: &Row,
    published: &Row,
    tenure: Tenure,
    log: &ActivationLog,
) -> bool {
    let own = log.domain(row);
    row.outcome == Some(Outcome::Acknowledged)
        && own < tenure
        && !omission_forced(rows, row, own, log, Some(published))
        && match row.covers {
            Some(cover) => cover.contains(published.version),
            None => {
                let publishing =
                    segments(rows, published, log).map_or(log.domain(published), |(low, _)| low);
                own > publishing || (own == publishing && precedes(rows, published, row, own, log))
            }
        }
}

/// What the activated tenure owes captured `entry`. `live` holds the
/// history's live rows and the visibility ends its slot releases imply, the
/// evidence the key search reads. Each publication of the entry's label
/// that may take hold is one candidate for the publication the key search
/// lands, and a candidate keeps the entry when no earlier event removes it
/// in any legal order.
///
/// Where no candidate below the activated tenure carries the provider
/// witness, the tenure must restore the entry while some candidate keeps
/// it. Where one does, the candidates below the activated tenure alone are
/// read, each for its witness and for its removal, since a candidate that
/// takes hold in the activated tenure or above it is not the one the cut
/// captured. The tenure must restore the entry while a candidate without
/// the witness keeps it. Otherwise the entry is live-only when each
/// candidate carries the witness, or when each one without it is covered
/// in every legal order by an acknowledged invalidation below the
/// activated tenure ([`covers_in_every_order`]), so that none of those can
/// be the origin of a restore, whatever removes the entry under a candidate
/// that carries the witness. The tenure owes the entry nothing in every
/// other case: an effect that may have removed it under a candidate without
/// the witness excuses its omission and leaves a restore of it standing.
fn owed(live: &[&Row], log: &ActivationLog, activation: &Activation, entry: &Row) -> Owed {
    let tenure = activation.tenure;
    let (key, label) = (entry.key(), entry.label);
    let effect = |row: &Row, kinds: &[ActionKind]| {
        kinds.contains(&row.kind) && row.key() == key && segments(live, row, log).is_some()
    };
    let publication = |row: &Row| effect(row, &[ActionKind::Publish, ActionKind::Replace]);
    let mut candidates: Vec<(&Row, Option<Tenure>)> = publications(live, log, entry)
        .into_iter()
        .map(|(row, segment)| (row, Some(segment)))
        .collect();
    if candidates.is_empty() {
        candidates.push((entry, None));
    }
    let below = |row: &Row| {
        segments(live, row, log).map_or(log.place(row).tenure(), |(low, _)| low) < tenure
    };
    let first_restore = live
        .iter()
        .filter(|row| {
            row.kind == ActionKind::Restore
                && row.records_event()
                && log.tag(row) == tenure
                && row.key() == key
                && row.label == label
        })
        .filter_map(|row| row.responded)
        .min();
    let removed = |published: &Row| {
        for row in live
            .iter()
            .copied()
            .filter(|row| row.key() == key && below(row))
        {
            if row.label != label && publication(row) {
                if after(live, row, published, log) {
                    return true;
                }
            } else if row.label == label && row.records_event() {
                let removal = row.kind == ActionKind::Expire
                    || (row.kind == ActionKind::VisibilityEnded
                        && row.cause == Some(VisibilityCause::Expiry))
                    || row.is_logical_eviction();
                if removal && entry.responded < row.responded && row.responded < Some(activation.at)
                {
                    return true;
                }
            }
        }
        live.iter().copied().any(|row| {
            row.kind == ActionKind::Invalidate
                && row.key() == key
                && invalidated(live, row, published, tenure, first_restore, log)
        })
    };
    let kept = |&(published, _): &(&Row, Option<Tenure>)| !removed(published);
    let covered = |&(published, _): &(&Row, Option<Tenure>)| {
        live.iter().copied().any(|row| {
            row.kind == ActionKind::Invalidate
                && row.key() == key
                && covers_in_every_order(live, row, published, tenure, log)
        })
    };
    let captured_from = |witnessed: bool| {
        candidates.iter().filter(move |(published, segment)| {
            segment.is_some_and(|segment| segment < tenure)
                && published.provider.is_some() == witnessed
        })
    };
    if captured_from(true).next().is_none() {
        return if candidates.iter().any(kept) {
            Owed::Restore
        } else {
            Owed::Nothing
        };
    }
    if captured_from(false).any(kept) {
        Owed::Restore
    } else if captured_from(false).all(covered) {
        Owed::Omission
    } else {
        Owed::Nothing
    }
}

/// The publications of `named`'s key and label that may take hold, each
/// with the segment it may take hold in. `named` is a captured entry, and
/// `live` holds the rows [`owed`] reads.
pub(super) fn publications<'r>(
    live: &[&'r Row],
    log: &ActivationLog,
    named: &Row,
) -> Vec<(&'r Row, Tenure)> {
    live.iter()
        .copied()
        .filter(|row| {
            matches!(row.kind, ActionKind::Publish | ActionKind::Replace)
                && row.key() == named.key()
                && row.label == named.label
        })
        .filter_map(|row| Some((row, segments(live, row, log)?.0)))
        .collect()
}

/// The response ordinal of the latest capture recorded before `activation`.
/// A cut record is no capture: it names no entry a cold start could lose.
fn captured_before(rows: &[&Row], activation: &Activation) -> Option<Ordinal> {
    rows.iter()
        .filter(|row| row.kind == ActionKind::Captured && row.records_event())
        .filter_map(|row| row.responded)
        .filter(|&responded| responded < activation.at)
        .max()
}

/// The response ordinal of the first lookup `tenure` answered.
fn first_lookup(rows: &[&Row], log: &ActivationLog, activation: &Activation) -> Option<Ordinal> {
    rows.iter()
        .filter(|row| {
            row.kind == ActionKind::Lookup
                && row.outcome.is_some_and(Outcome::is_answer)
                && log.tag(row) == activation.tenure
        })
        .filter_map(|row| row.responded)
        .min()
}

/// Whether a damage row that `names` accepts was recorded after `captured`,
/// at or below `activation`'s tenure, and before `serving`; a `serving` of
/// `None` sets no upper bound. Retention passes its tenure's first lookup as
/// `serving`, and preservation the first answered lookup of the member's
/// own key. `names` reads each such row beside every one within the upper
/// bounds, also those ahead of `captured`.
pub(super) fn damaged_before(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    captured: Option<Ordinal>,
    serving: Option<Ordinal>,
    names: impl Fn(&Row, &[&Row]) -> bool,
) -> bool {
    let bounded = rows.iter().copied().filter(|row| {
        row.kind == ActionKind::Damaged
            && row.records_event()
            && serving.is_none_or(|serving| row.responded < Some(serving))
            && log.tag(row) <= activation.tenure
    });
    let bounded: Vec<&Row> = bounded.collect();
    let mut behind = bounded.iter().filter(|row| row.responded > captured);
    behind.any(|row| names(row, &bounded))
}

/// [`damaged_before`] bounded by the first lookup `activation`'s tenure
/// answered.
fn damaged_before_serving(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    captured: Option<Ordinal>,
    names: impl Fn(&Row, &[&Row]) -> bool,
) -> bool {
    let serving = first_lookup(rows, log, activation);
    damaged_before(rows, log, activation, captured, serving, names)
}

/// Whether `damage` accounts for the loss of `entry` when `activation` is
/// judged. It does where a row of `refused`, the activation's [`refusals`],
/// names its unit, and it stands ahead of each of them and of the tenure's
/// first answered lookup, whatever units the entry holds. It
/// does as well where it names the entry's row
/// unit or payload unit and nothing retired it. A read behind the damage row
/// that must have read the named unit whole retires it, and where the two
/// units bear one number a read of either does:
///
/// - for the row unit, a restore of the entry from the activation's cut
///   that began after the row and answered before the activation, or that
///   began after the row in its tenure, and whose captures name the unit,
///   alone or beside others judged with it;
/// - for the payload unit, a complete delivery of the entry's label that
///   responded before the activation and whose lookup comes after the row,
///   where each copy that can have supplied the answer stands on the unit.
///
/// Captures on more than one row unit leave open which of them the restore
/// read, so they are judged together, against `bounded`, the damage rows that
/// can excuse a loss at the activation. Were a row unit the one that the
/// restore read, a capture on that unit would stay excused only by a row
/// behind the capture that names the row unit behind the restore's start, or
/// the payload unit with no delivery to retire it. Where every capture on one
/// of the row units stays excused so, the restore may have read that unit, and
/// it retires nothing. Where each of the row units has a capture that loses
/// its excuse, the entry is lost whichever the restore read. Each capture of
/// the entry by the cut ahead of the judged activation is asked, also one that
/// an eviction ended ahead of the restore, since that restore put the entry
/// back.
///
/// Two copies can have supplied an answer. The restored copy can have unless
/// the lookup comes before each restore of the entry in its tenure; the
/// restore's captures say where it stands. The tenure's own copy can have
/// unless the lookup comes after such a restore; the tenure's captures of the
/// entry ahead of its first restore's start say where it stands, and all of
/// them do where the tenure restored nothing. Captures on two payload units,
/// and no capture, leave a doubt, and a doubt retires nothing.
///
/// [`precedes`] tells what comes before the lookup: by the intervals or the
/// clock samples of the two, or around one more operation of the lookup's
/// tenure. A damage row carries no clock sample, so it comes before a lookup
/// that it overlaps only where such an operation began behind the damage and
/// comes before the lookup itself.
///
/// A restore that was open at the damage may have read the unit ahead of it,
/// so it counts from its start, which is its response where the row records no
/// invocation. A restore's captures are those of the entry by the restore's
/// cut ahead of the restoring tenure's activation, which is the judged one or
/// an earlier one: the load read none recorded later. A capture of the
/// tenure's own copy behind the answer counts as one ahead of it: between
/// restores an entry stands on two payload units only if it moved, no product
/// code writes a move, and the later capture is then the one sign that the
/// answer may have come from the other unit. What a capture behind the start
/// of the tenure's first restore says of the restored copy is not read: it
/// could tell which capture the restore read, or settle a doubt inside a
/// restore that a script leaves open, and it could raise a doubt where a move
/// follows the restore.
///
/// Four limits keep an excuse that a read behind the damage makes false. A
/// restore of another entry that the same row unit holds retires nothing. A
/// read that began again behind the damage on a lease that a refused read
/// returned retires nothing. Where one cut captured the entry on two payload
/// units, its captures are not judged together against a delivery, though it
/// read one of the two whole: one cut names two only if the entry moved. A
/// delivery whose lookup comes after no restore of its tenure retires nothing
/// where no capture says where the tenure's own copy stands, also in a tenure
/// that never published the label, whose answer the restored copy alone can have
/// supplied; the [definition](super::retention_definition) judges no delivery,
/// so no comparison with it shows this one.
///
/// For row-unit damage, the judge counts every matching capture of the judged
/// cut as a witness, including one the activation no longer owes after ends
/// and restores are placed in tenure order. If those extra witnesses rule out
/// the last possible restore source that would leave the omission excused, the
/// judge can wrongly report it as lost; no history passes by this limit.
///
/// Evidence from after the activation, in a later tenure, judges only later
/// activations.
pub(super) fn damages(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    refused: &[&Row],
    damage: &Row,
    bounded: &[&Row],
    entry: &Row,
) -> bool {
    let Some(((row_unit, payload), unit)) = entry.captured_units.zip(damage.damaged_unit) else {
        return false;
    };
    let ahead_of = |at: Option<Ordinal>| at.is_none_or(|at| damage.responded < Some(at));
    if refused.iter().any(|row| row.damaged_unit == Some(unit))
        && refused.iter().all(|row| ahead_of(row.responded))
        && ahead_of(first_lookup(rows, log, activation))
    {
        return true;
    }
    if unit != row_unit && unit != payload {
        return false;
    }
    let of_entry = |row: &Row| row.key() == entry.key() && row.label == entry.label;
    let restored =
        |row: &Row| row.kind == ActionKind::Restore && row.records_event() && of_entry(row);
    let began = |row: &Row| Some(Ordinal(row.interval().0));
    // The captures of the entry by the cut that `opened` activated, ahead of that activation.
    let captures_at = |opened: &Activation| -> Vec<&Row> {
        let captured = opened.cut.map(|cut| captured_in(rows, opened, cut));
        let captured = captured.into_iter().flatten();
        captured.filter(|row| of_entry(row)).collect()
    };
    // The captures that `restore` can have read.
    let read_by = |restore: &Row| {
        let opened = |opened: &&Activation| opened.tenure == log.tag(restore);
        let opened = log.activations().iter().find(opened);
        opened.map_or_else(Vec::new, captures_at)
    };
    // Whether `first` comes before `lookup` in its tenure's order.
    let before = |first: &Row, lookup: &Row| precedes(rows, first, lookup, log.tag(lookup), log);
    // The payload unit that `captured` name, where each of them names it.
    let named = |captured: Vec<&Row>| {
        let payload_of = |row: &Row| row.captured_units.map(|(_, payload)| payload);
        let named = payload_of(captured.first()?)?;
        let mut captured = captured.iter();
        captured
            .all(|row| payload_of(row) == Some(named))
            .then_some(named)
    };
    // The unit that `lookup`'s answer was read from, where each copy that can have supplied it stands on one: the
    // tenure's own copy unless a restore comes before the lookup, and the restored copy unless the lookup comes before
    // each restore. The restores of one tenure name one cut, so any of them says where the restored copy stands.
    let answered_from = |lookup: &Row| {
        let in_tenure = |row: &Row| log.tag(row) == log.tag(lookup);
        let mut restores = rows.iter().filter(|row| restored(row) && in_tenure(row));
        let first = restores.clone().map(|row| began(row)).min();
        let own = || {
            let own = rows.iter().copied().filter(|row| {
                row.kind == ActionKind::Captured
                    && row.records_event()
                    && of_entry(row)
                    && in_tenure(row)
                    && first.is_none_or(|first| row.responded < first)
            });
            named(own.collect())
        };
        let replaced = restores.clone().any(|restore| before(restore, lookup));
        match restores.find(|restore| !before(lookup, restore)) {
            None => own(),
            Some(restore) => {
                named(read_by(restore)).filter(|&unit| replaced || own() == Some(unit))
            }
        }
    };
    let payload_read = |damage: &Row| {
        rows.iter().any(|row| {
            row.kind == ActionKind::Deliver
                && row.outcome == Some(Outcome::Complete)
                && of_entry(row)
                && row.responded < Some(activation.at)
                && rows.iter().any(|lookup| {
                    lookup.kind == ActionKind::Lookup
                        && lookup.op == row.op
                        && before(damage, lookup)
                        && answered_from(lookup) == damage.damaged_unit
                })
        })
    };
    // Whether a damage row still excuses `capture` if `restore` read the capture's row unit.
    let stays = |capture: &Row, restore: &Row| {
        let (row_unit, payload) = capture.captured_units.unzip();
        bounded.iter().any(|row| {
            let (on_row, on_payload) = (row.damaged_unit == row_unit, row.damaged_unit == payload);
            (on_row || on_payload)
                && row.responded > capture.responded
                && !(on_row && began(restore) > row.responded)
                && !(on_payload && payload_read(row))
        })
    };
    let row_unit_of = |capture: &Row| capture.captured_units.map(|(row_unit, _)| row_unit);
    let row_read = || {
        let judged = captures_at(activation);
        rows.iter().any(|row| {
            let read = || read_by(row).into_iter().map(row_unit_of);
            let unexcused = |of: Option<u32>| {
                let mut on_it = judged.iter().filter(|capture| row_unit_of(capture) == of);
                on_it.any(|capture| !stays(capture, row))
            };
            restored(row)
                && row.cut == activation.cut
                && began(row) > damage.responded
                && (row.responded < Some(activation.at) || log.tag(row) == activation.tenure)
                && read().any(|of| of == Some(unit))
                && read().all(unexcused)
        })
    };
    !((unit == row_unit && row_read()) || (unit == payload && payload_read(damage)))
}

/// The capture rows of `cut` before `activation`: one row for each recorded capture, so an entry the cut captured twice stands twice.
pub(super) fn captured_in<'r>(
    rows: &[&'r Row],
    activation: &Activation,
    cut: CutId,
) -> Vec<&'r Row> {
    rows.iter()
        .copied()
        .filter(|row| {
            row.kind == ActionKind::Captured
                && row.records_event()
                && row.cut == Some(cut)
                && row.responded < Some(activation.at)
        })
        .collect()
}

/// Whether a cut record names `cut` before `activation`: the history
/// records that the cut exists, whatever entries it holds.
fn recorded_before(rows: &[&Row], activation: &Activation, cut: CutId) -> bool {
    rows.iter().any(|row| {
        row.kind == ActionKind::CutRecorded
            && row.records_event()
            && row.cut == Some(cut)
            && row.responded < Some(activation.at)
    })
}

/// Whether `row` stands behind `activation` and ahead of the next activation.
fn in_span(row: &Row, log: &ActivationLog, activation: &Activation) -> bool {
    row.responded > Some(activation.at) && log.latest(row) == activation.tenure
}

/// The response ordinal of the drop of `activation`'s cut by its own tenure.
/// The tenure tag and the cut identify the drop within the activation's
/// span.
fn dropped_by(rows: &[&Row], log: &ActivationLog, activation: &Activation) -> Option<Ordinal> {
    DROP_QUALIFICATIONS.with(|count| count.set(count.get() + 1));
    let cut = activation.cut?;
    let tenure = activation.tenure;
    let dropped = rows
        .iter()
        .filter(|row| {
            row.kind == ActionKind::Dropped
                && row.records_event()
                && row.tenure == Some(tenure)
                && row.cut == Some(cut)
                && row.load_cause.is_some_and(LoadCause::counts)
                && in_span(row, log, activation)
        })
        .filter_map(|row| row.responded)
        .min()?;
    (!uses_cut(rows, log, tenure, cut)).then_some(dropped)
}

/// The `LoadRefused` rows of `activation`'s tenure and cut in the activation's span, each naming a journal block that
/// the load read, and none once the tenure made use of the cut ([`uses_cut`]).
pub(super) fn refusals<'r>(
    rows: &[&'r Row],
    log: &ActivationLog,
    activation: &Activation,
) -> Vec<&'r Row> {
    let (tenure, Some(cut)) = (activation.tenure, activation.cut) else {
        return Vec::new();
    };
    if uses_cut(rows, log, tenure, cut) {
        return Vec::new();
    }
    (rows.iter().copied())
        .filter(|row| {
            row.kind == ActionKind::LoadRefused
                && row.records_event()
                && row.tenure == Some(tenure)
                && row.cut == Some(cut)
                && in_span(row, log, activation)
        })
        .collect()
}

/// Whether `tenure` made use of `cut` or acted beside it: it restored an
/// entry from the cut, answered a live lookup with an outcome that carries
/// information, ended an entry's visibility, wrote, or acknowledged a live
/// fill.
fn uses_cut(rows: &[&Row], log: &ActivationLog, tenure: Tenure, cut: CutId) -> bool {
    rows.iter().any(|row| {
        let restored = row.kind == ActionKind::Restore && row.cut == Some(cut);
        let live = !row.evidence.is_recovery();
        let answered = live && row.kind == ActionKind::Lookup;
        let removed = live
            && matches!(
                row.kind,
                ActionKind::Evict | ActionKind::Expire | ActionKind::VisibilityEnded
            );
        let wrote = live
            && matches!(
                row.kind,
                ActionKind::Publish | ActionKind::Replace | ActionKind::Invalidate
            );
        let filled =
            live && row.kind == ActionKind::Fill && row.outcome == Some(Outcome::Acknowledged);
        (restored || answered || removed || wrote || filled)
            && row.records_event()
            && log.tag(row) == tenure
    })
}

/// `used_drops` returns one flag per drop in `history`, in row order. The flag is `true` if the drop's tenure used
/// the index it loaded from the dropped cut ([`uses_cut`]).
pub(crate) fn used_drops(history: &History) -> Vec<bool> {
    let rows: Vec<&Row> = history.rows().iter().collect();
    let log = ActivationLog::of(&rows);
    let of_a_cut = |row: &&&Row| matches!(row.kind, ActionKind::Dropped | ActionKind::LoadRefused);
    let drops = rows.iter().filter(of_a_cut);
    let used = drops.map(|drop| {
        let (Ok(log), Some(tenure), Some(cut)) = (&log, drop.tenure, drop.cut) else {
            return false;
        };
        uses_cut(&rows, log, tenure, cut)
    });
    used.collect()
}

/// `behind_drop` returns the latest activation before `activation` that
/// names a cut when its tenure dropped that cut ([`dropped_by`]). A recorded
/// capture or cut record ends drop-based cold-start admission when its
/// response ordinal falls strictly between the drop ordinal and
/// `activation.at`.
fn behind_drop<'l>(
    rows: &[&Row],
    log: &'l ActivationLog,
    activation: &Activation,
    drops: &[(&Activation, Ordinal)],
) -> Option<&'l Activation> {
    let named = (log.activations().iter())
        .filter(|earlier| earlier.at < activation.at && earlier.cut.is_some())
        .max_by_key(|earlier| earlier.at)?;
    let &(_, dropped) = drops.iter().find(|(dropper, _)| dropper.at == named.at)?;
    let ended = rows.iter().any(|row| {
        matches!(row.kind, ActionKind::Captured | ActionKind::CutRecorded)
            && row.records_event()
            && row.responded > Some(dropped)
            && row.responded < Some(activation.at)
    });
    (!ended).then_some(named)
}

thread_local! {
    pub(super) static CARRIED_EVALUATIONS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    pub(super) static DROP_QUALIFICATIONS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    pub(super) static ORDER_SEARCH_LIMIT: std::cell::Cell<u32> = const { std::cell::Cell::new(SEARCH_BOUND) };
}

/// `Residency` tracks the member's state as the search orders restores,
/// removals and lookups within one tenure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Residency {
    Unheld,
    Start,
    Held,
    Removed,
}

impl Residency {
    /// `after` returns the residency following `step`, or `None` if the
    /// transition is illegal.
    fn after(self, step: &Row) -> Option<Self> {
        match (step.kind, self) {
            (ActionKind::Restore, _) => Some(Self::Held),
            (ActionKind::Lookup, Self::Held | Self::Start) => Some(self),
            (ActionKind::Lookup, _) | (ActionKind::VisibilityEnded, Self::Unheld) => None,
            (ActionKind::VisibilityEnded, _) | (_, Self::Held | Self::Start) => Some(Self::Removed),
            _ => None,
        }
    }
}

fn fits(
    rows: &[&Row],
    (before, waits): (&[u128], &[u128]),
    (steps, goal): (u128, u128),
    start: Residency,
    budget: &mut SearchBudget,
) -> Result<bool, Inconclusive> {
    let mut seen = std::collections::HashSet::new();
    let mut open = vec![(0_u128, start)];
    while let Some((placed, residency)) = open.pop() {
        if placed & goal == goal {
            return Ok(true);
        }
        if !seen.insert((placed, residency)) {
            continue;
        }
        budget.expand()?;
        let resident = matches!(residency, Residency::Held | Residency::Start);
        for (next, step) in rows.iter().enumerate() {
            let bit = 1_u128 << next;
            if steps & bit == 0 || placed & bit != 0 || before[next] & steps & !placed != 0 {
                continue;
            }
            if resident && waits[next] & !placed != 0 {
                continue;
            }
            if let Some(residency) = residency.after(step) {
                open.push((placed | bit, residency));
            }
        }
    }
    Ok(false)
}

/// `Excuse` names a candidate witness for a visibility end by expiry: a
/// clock sample at or past a publication's deadline, a member removal, or
/// an invalidation that covers the publication ([`Member::excuse`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Excuse {
    Sample,
    Removal,
    Cover,
}

/// One labelled entry of a dropped cut, with the rows that decide which
/// tenures behind the drop hold the entry's key and label.
struct Member<'r> {
    rows: &'r [&'r Row],
    live: &'r [&'r Row],
    log: &'r ActivationLog,
    entry: &'r Row,
    /// The tenure that dropped the cut.
    dropper: Tenure,
    /// The response ordinal of the drop.
    dropped: Ordinal,
    hit: &'r Row,
    serving: Tenure,
    /// Each `Member` judgment considers at most one publication of the
    /// member's label as a holder or supplier across the tenures behind the
    /// drop. With `landed` set to `None`, the judgment considers restores
    /// alone.
    landed: Option<&'r Row>,
    carried: std::cell::RefCell<std::collections::BTreeMap<usize, Result<bool, Inconclusive>>>,
}

/// `Ok(true)` when an alternative is `Ok(true)`, else the first `Err`, else
/// `Ok(false)`.
fn any_held(
    alternatives: impl Iterator<Item = Result<bool, Inconclusive>>,
) -> Result<bool, Inconclusive> {
    let mut unknown = None;
    for alternative in alternatives {
        match alternative {
            Ok(true) => return Ok(true),
            Ok(false) => {}
            Err(reason) => unknown = unknown.or(Some(reason)),
        }
    }
    unknown.map_or(Ok(false), Err)
}

impl Member<'_> {
    fn names(&self, row: &Row) -> bool {
        row.key() == self.entry.key() && row.label == self.entry.label
    }

    fn names_hit(&self, hit: &Row) -> bool {
        hit.acquired_key() == self.entry.key() && hit.label == self.entry.label
    }

    /// [`Member::held_while`] with every publication and restore counted.
    fn held(&self, activation: &Activation, bound: &Row) -> Result<bool, Inconclusive> {
        self.held_while(activation, bound, &|_| Ok(true))
    }

    fn used(&self, row: &Row) -> bool {
        let key = self.entry.key();
        let ended =
            row.kind == ActionKind::VisibilityEnded && row.records_event() && row.key() == key;
        (selects_published(row, key) || ended) && row.label == self.entry.label
    }

    fn removes(&self, row: &Row, tenure: Tenure) -> bool {
        matches!(
            row.kind,
            ActionKind::Evict | ActionKind::Expire | ActionKind::VisibilityEnded
        ) && row.records_event()
            && self.names(row)
            && self.log.tag(row) == tenure
    }

    /// The segments `invalidation` may take effect in: its own when it is
    /// acknowledged, and its open landings otherwise.
    fn effects(&self, invalidation: &Row) -> Vec<Tenure> {
        if invalidation.outcome == Some(Outcome::Acknowledged) {
            vec![self.log.domain(invalidation)]
        } else {
            open_landings(self.live, invalidation, self.log, None)
        }
    }

    /// The segments in which `invalidation` may take effect, cover the
    /// member's landed `publication` and excuse `ended`, a visibility end by
    /// expiry recorded in `tenure`. A hit, an expired lookup, a restore,
    /// an expiry or an eviction of the member selects its label uncovered.
    /// The invalidation excuses `ended` by taking effect before it, so such
    /// a use rules out every landing when it follows `ended`: in a later
    /// tenure than `tenure`, or in `tenure` where [`precedes`] orders
    /// `ended` before the use.
    /// For a cancelled or timed-out invalidation, such a use also rules out
    /// a candidate landing tenure if the use occurs in a later tenure or
    /// starts in the same tenure after the invalidation's landing window
    /// ends.
    fn covering(
        &self,
        invalidation: &Row,
        publication: &Row,
        ended: &Row,
        tenure: Tenure,
    ) -> Vec<Tenure> {
        let pending = invalidation.outcome != Some(Outcome::Acknowledged);
        let window = invalidation.interval().1;
        let uses = || {
            (self.live.iter()).filter(|used| {
                selects_published(used, publication.key()) && used.label == publication.label
            })
        };
        let follows = uses().any(|used| {
            let used_in = self.log.tag(used);
            used_in > tenure
                || (used_in == tenure && precedes(self.live, ended, used, tenure, self.log))
        });
        if follows {
            return Vec::new();
        }
        let selected = |segment: Tenure| {
            uses().any(|used| {
                let used_in = self.log.tag(used);
                used_in > segment || (used_in == segment && window < used.interval().0)
            })
        };
        let mut landings = self.effects(invalidation);
        landings.retain(|&segment| !(pending && selected(segment)));
        landings
    }

    /// Whether an acknowledged invalidation of the member's key covers
    /// `publication` at the hit in every legal order in which the
    /// publication lands in `landing` before the hit. A cover that names
    /// the publication's version counts when it takes effect below the hit's
    /// tenure, in that tenure where [`precedes`] orders it before the hit, or
    /// in `landing` where [`precedes`] orders it before the publication:
    /// coverage of a named version is permanent. For a `landing` below the
    /// hit's tenure, the hit follows a restore of the member in the hit's
    /// tenure, so a cover in the hit's tenure also counts where
    /// [`precedes`] orders the cover before each restore of the member that
    /// the hit can follow. A recorded removal of the member in the hit's
    /// tenure rules out the restore when [`precedes`] orders the restore
    /// before the removal and the removal before the hit. A cover in the
    /// hit's tenure counts when every restore is ruled out. An unversioned invalidation
    /// covers the labels its key holds when it takes effect, so it counts
    /// when it takes effect before the hit in one of the first two ways and
    /// after the publication: above `landing`, or in `landing` where
    /// [`precedes`] orders the publication before it. It also counts in
    /// `landing` where the publication's acknowledged fill responded before
    /// the invalidation was invoked: the invalidation revokes that fill when
    /// it takes effect first, and covers the label when the publication does.
    fn covered(&self, publication: &Row, landing: Tenure) -> bool {
        let ordered = |first: &Row, last: &Row, segment: Tenure| {
            precedes(self.live, first, last, segment, self.log)
        };
        let removed = |restore: &Row| {
            self.live.iter().any(|removal| {
                self.removes(removal, self.serving)
                    && ordered(restore, removal, self.serving)
                    && ordered(removal, self.hit, self.serving)
            })
        };
        let ahead_of_each_restore = |invalidation: &Row| {
            let mut restores = self.rows.iter().filter(|restore| {
                restore.kind == ActionKind::Restore
                    && restore.records_event()
                    && self.names(restore)
                    && self.log.tag(restore) == self.serving
                    && restore.interval().0 < self.hit.interval().1
                    && !ordered(self.hit, restore, self.serving)
                    && !removed(restore)
            });
            restores.all(|restore| ordered(invalidation, restore, self.serving))
        };
        self.invalidations(publication).any(|invalidation| {
            let landed = self.log.domain(invalidation);
            let named =
                (invalidation.covers).is_some_and(|cover| cover.contains(publication.version));
            self.covers_at(invalidation, publication, landing, self.hit, self.serving)
                || (named
                    && ((landed == landing && ordered(invalidation, publication, landed))
                        || (landing < landed
                            && landed == self.serving
                            && ahead_of_each_restore(invalidation))))
        })
    }

    fn invalidations<'a>(&'a self, publication: &'a Row) -> impl Iterator<Item = &'a Row> + 'a {
        self.live.iter().copied().filter(move |invalidation| {
            invalidation.kind == ActionKind::Invalidate
                && invalidation.outcome == Some(Outcome::Acknowledged)
                && invalidation.key() == publication.key()
        })
    }

    /// Whether acknowledged `invalidation` covers `publication`, landed in
    /// `landing`, before `bound`, a row of tenure `at`, in every legal order.
    /// The invalidation takes effect before `bound` when it lands below `at`,
    /// or in `at` where it takes effect before `bound` in every legal order
    /// ([`Member::ahead`]). A cover that
    /// names the publication's version then counts in any order against the
    /// publication. An unversioned invalidation then counts when it takes
    /// effect after the publication: above `landing`, or in `landing` where
    /// [`precedes`] orders the publication before it or the publication's
    /// acknowledged fill responded before the invalidation was invoked.
    fn covers_at(
        &self,
        invalidation: &Row,
        publication: &Row,
        landing: Tenure,
        bound: &Row,
        at: Tenure,
    ) -> bool {
        let landed = self.log.domain(invalidation);
        let ordered = |first: &Row, last: &Row| precedes(self.live, first, last, landed, self.log);
        let filled_before = || {
            self.live.iter().any(|fill| {
                fill.kind == ActionKind::Fill
                    && fill.op == publication.op
                    && fill.outcome == Some(Outcome::Acknowledged)
                    && self.log.tag(fill) == landing
                    && fill.responded < invalidation.invoked
            })
        };
        (landed < at || (landed == at && self.ahead(invalidation, bound, landed)))
            && match invalidation.covers {
                Some(cover) => cover.contains(publication.version),
                None => {
                    landing < landed
                        || (landing == landed
                            && (ordered(publication, invalidation) || filled_before()))
                }
            }
    }

    /// Whether acknowledged `invalidation`, landed in `tenure`, takes effect
    /// before `bound` in every legal order. [`precedes`] orders the two
    /// rows, or it orders before `bound` a visibility end by expiry of
    /// another label of the key, recorded in `tenure`, that follows
    /// `invalidation` in every legal order ([`Member::excused_by`]): the
    /// key model accepts a visibility end by expiry ahead of its label's
    /// deadline once an invalidation covers the label.
    fn ahead(&self, invalidation: &Row, bound: &Row, tenure: Tenure) -> bool {
        let ordered = |first: &Row, last: &Row| precedes(self.live, first, last, tenure, self.log);
        ordered(invalidation, bound)
            || self.live.iter().any(|ended| {
                ended.kind == ActionKind::VisibilityEnded
                    && ended.cause == Some(VisibilityCause::Expiry)
                    && ended.records_event()
                    && ended.key() == invalidation.key()
                    && ended.label != self.entry.label
                    && self.log.tag(ended) == tenure
                    && ordered(ended, bound)
                    && self.excused_by(ended, invalidation, tenure)
            })
    }

    /// Whether `ended`, a visibility end by expiry recorded in `tenure`,
    /// follows acknowledged `invalidation` in every legal order. Each
    /// publication of the end's label that may take hold lands in `tenure`,
    /// carries a version `invalidation` names, and outlives `ended` when
    /// only rows other than `invalidation` witness ([`Member::outlives`]).
    fn excused_by(&self, ended: &Row, invalidation: &Row, tenure: Tenure) -> bool {
        let mut publications = (self.live.iter().copied())
            .filter(|publication| {
                matches!(publication.kind, ActionKind::Publish | ActionKind::Replace)
                    && publication.key() == ended.key()
                    && publication.label == ended.label
                    && segments(self.live, publication, self.log).is_some()
            })
            .peekable();
        publications.peek().is_some()
            && publications.all(|publication| {
                let other = Member {
                    rows: self.rows,
                    live: self.live,
                    log: self.log,
                    entry: publication,
                    dropper: self.dropper,
                    dropped: self.dropped,
                    hit: self.hit,
                    serving: self.serving,
                    landed: None,
                    carried: Default::default(),
                };
                segments(self.live, publication, self.log) == Some((tenure, tenure))
                    && (invalidation.covers)
                        .is_some_and(|cover| cover.contains(publication.version))
                    && other.outlives(ended, publication, tenure, Some(invalidation))
            })
    }

    /// Whether the sample of `row`, an effect with an unrecorded target,
    /// satisfies the inclusive clock bounds of every placement in `tenure`
    /// ([`placements`]).
    fn sampled_in(&self, row: &Row, tenure: Tenure) -> bool {
        let Some(sample) = row.sample() else {
            return true;
        };
        let (place, latest) = (self.log.place(row), self.log.latest(row));
        (placements(self.live, row, place, latest, self.log).iter())
            .filter(|placement| placement.tenure == tenure)
            .all(|placement| {
                placement.floor.is_none_or(|floor| floor <= sample)
                    && (placement.ceiling).is_none_or(|ceiling| sample <= ceiling.sample)
            })
    }

    /// Whether `row`, a cancelled or timed-out publication with an
    /// unrecorded target, may take its sample in `tenure`. A hit, an
    /// expired lookup, a restore, an expiry, an eviction or a visibility
    /// end of a label needs a publication of that label to take hold. When
    /// such a use matches `row`'s key and label and `row` is the key's only
    /// publication of that label that may take hold, `row` lands in its
    /// fill's segment ([`segments`]) and samples that segment's clock.
    fn may_sample_in(&self, row: &Row, tenure: Tenure) -> bool {
        let (key, label) = (row.key(), row.label);
        let used = self.live.iter().any(|used| {
            let ended = used.kind == ActionKind::VisibilityEnded
                && used.records_event()
                && used.key() == key;
            (selects_published(used, key) || ended) && used.label == label
        });
        let alone = !self.live.iter().any(|other| {
            matches!(other.kind, ActionKind::Publish | ActionKind::Replace)
                && !std::ptr::eq(*other, row)
                && other.key() == key
                && other.label == label
                && segments(self.live, other, self.log).is_some()
        });
        !(used && alone)
            || segments(self.live, row, self.log)
                .is_some_and(|(low, high)| low <= tenure && tenure <= high)
    }

    fn read_before(row: &Row, ended: &Row, publication: &Row) -> bool {
        let key = publication.key();
        row.key() == key
            || (row.kind == ActionKind::Lookup && row.acquired_key() == key)
            || row.interval().1 < ended.interval().1
    }

    /// Whether `publication` remains within its deadline in every legal
    /// order when `ended`, a visibility end recorded in `tenure`, takes
    /// effect. Returns `false` when one of these rows may precede `ended`:
    /// a row that samples a second at or past the deadline, whose sample
    /// the key search may read before `ended` ([`Member::read_before`]),
    /// and whose
    /// placement admits `tenure` (an effect with an unrecorded target admits
    /// each segment from its floor through its latest whose clock bounds
    /// hold its sample, [`Member::sampled_in`], and in which it may take
    /// that sample, [`Member::may_sample_in`]); an eviction or an
    /// expiry of the member recorded in `tenure`; a visibility end of the
    /// member recorded in `tenure` and
    /// caused by eviction, collision collateral or grace end; or an
    /// invalidation that can cover the publication. A restore of the member
    /// in `tenure` that [`precedes`] orders after such a removal and before
    /// `ended` makes the label resident again ([`Member::resupplied`]), so
    /// the removal counts only
    /// for an end that some legal order places ahead of that restore. A
    /// logical eviction that selects the member resident takes effect
    /// behind one end of each current fill of the key
    /// ([`Member::awaited`]), so it counts only when, for each such fill,
    /// at least one end can precede both the eviction and `ended`. An
    /// invalidation that
    /// names the publication's version covers it when it may take effect in
    /// `tenure` or below. An unversioned invalidation covers it when it may
    /// take effect in `tenure` and some legal order places the publication
    /// before it. [`Member::covering`] gives the tenures in which an
    /// invalidation may take effect with the publication landed and `ended`
    /// excused. The key
    /// model accepts a visibility
    /// end of a label that such a removal or cover already took out,
    /// whatever the label's deadline. When `apart` identifies a row, only
    /// other rows can witness expiry, removal, or coverage.
    fn outlives(
        &self,
        ended: &Row,
        publication: &Row,
        tenure: Tenure,
        apart: Option<&Row>,
    ) -> bool {
        !self.live.iter().any(|row| {
            !apart.is_some_and(|apart| std::ptr::eq(*row, apart))
                && self.excuse(row, ended, publication, tenure).is_some()
        })
    }

    fn excuse(&self, row: &Row, ended: &Row, publication: &Row, tenure: Tenure) -> Option<Excuse> {
        if precedes(self.live, ended, row, tenure, self.log) {
            return None;
        }
        let admits = |row: &Row| match self.log.place(row) {
            Place::In(placed) => placed == tenure,
            Place::AtLeast(floor) => {
                floor <= tenure
                    && tenure <= self.log.latest(row)
                    && self.sampled_in(row, tenure)
                    && self.may_sample_in(row, tenure)
            }
        };
        let sampled = row.samples_clock()
            && admits(row)
            && Self::read_before(row, ended, publication)
            && expired(publication.deadline, row.clock);
        if sampled {
            return Some(Excuse::Sample);
        }
        let behind = |end: &&Row| {
            precedes(self.live, ended, end, tenure, self.log)
                || precedes(self.live, row, end, tenure, self.log)
        };
        let removed = self.removes(row, tenure)
            && !(row.kind == ActionKind::VisibilityEnded
                && row.cause == Some(VisibilityCause::Expiry))
            && !self.resupplied(row, ended, tenure)
            && !(self.awaited(row, tenure).iter()).any(|ends| ends.iter().all(behind));
        if removed {
            return Some(Excuse::Removal);
        }
        let covering = || self.covering(row, publication, ended, tenure);
        let covers = row.kind == ActionKind::Invalidate
            && row.key() == publication.key()
            && match row.covers {
                Some(cover) => {
                    cover.contains(publication.version)
                        && covering().iter().any(|&landed| landed <= tenure)
                }
                None => {
                    covering().contains(&tenure)
                        && !precedes(self.live, row, publication, tenure, self.log)
                }
            };
        covers.then_some(Excuse::Cover)
    }

    /// Whether a restore of the member recorded in `tenure` makes its label
    /// resident again between `removal` and `bound` in every legal order:
    /// [`precedes`] orders `removal` before the restore and the restore
    /// before `bound`.
    fn resupplied(&self, removal: &Row, bound: &Row, tenure: Tenure) -> bool {
        self.live.iter().any(|restore| {
            restore.kind == ActionKind::Restore
                && restore.records_event()
                && self.names(restore)
                && self.log.tag(restore) == tenure
                && precedes(self.live, removal, restore, tenure, self.log)
                && precedes(self.live, restore, bound, tenure, self.log)
        })
    }

    /// Whether `used`, a use of the member in `tenure`, is illegal once
    /// `publication` lands in `tenure`: a hit at which the publication's
    /// deadline has passed, an expired lookup or a recorded expiry before
    /// that deadline, or a visibility end by expiry that the publication
    /// outlives ([`Member::outlives`]). A label publishes once, so the
    /// publication's deadline judges every such use of `tenure`. A hit, an
    /// expired lookup, a restore, an expiry or an eviction selects its label
    /// uncovered, so each is also illegal where an acknowledged invalidation
    /// covers the publication before that use in every legal order
    /// ([`Member::selects_covered`]). The key model accepts a visibility end of a
    /// covered label.
    fn contradicts(&self, used: &Row, publication: &Row, tenure: Tenure) -> bool {
        let lapsed = match (used.kind, used.outcome) {
            (ActionKind::Lookup, Some(Outcome::Hit)) => expired(publication.deadline, used.clock),
            (ActionKind::Lookup, Some(Outcome::Expired)) | (ActionKind::Expire, _) => {
                !expired(publication.deadline, used.clock)
            }
            (ActionKind::VisibilityEnded, _) => {
                used.cause == Some(VisibilityCause::Expiry)
                    && self.outlives(used, publication, tenure, None)
            }
            _ => false,
        };
        lapsed || self.selects_covered(used, publication, tenure, tenure)
    }

    /// Whether `used`, a use of the member in tenure `at`, selects its label
    /// uncovered where an acknowledged invalidation covers `publication`,
    /// landed in `landing`, before `used` in every legal order
    /// ([`Member::covers_at`]). A hit, an expired lookup, a restore, an
    /// expiry and an eviction select their label uncovered.
    fn selects_covered(&self, used: &Row, publication: &Row, landing: Tenure, at: Tenure) -> bool {
        used.kind != ActionKind::VisibilityEnded
            && (self.invalidations(publication))
                .any(|invalidation| self.covers_at(invalidation, publication, landing, used, at))
    }

    /// Whether a use of the member rules out `publication` landing in
    /// `tenure`: a use that ended before the publication began or that
    /// belongs to an earlier tenure, or a use of `tenure` that
    /// [`precedes`] orders before the publication or that
    /// [`Member::contradicts`] finds illegal once the publication lands.
    /// A later use that requires an uncovered label rules out landing
    /// `publication` in `tenure` if every legal order places the covering
    /// invalidation before the use ([`Member::selects_covered`]).
    fn served(&self, publication: &Row, tenure: Tenure) -> bool {
        self.live.iter().any(|used| {
            self.used(used) && {
                let used_in = self.log.tag(used);
                used.interval().1 < publication.interval().0
                    || used_in < tenure
                    || (used_in == tenure
                        && (self.contradicts(used, publication, tenure)
                            || precedes(self.live, used, publication, tenure, self.log)))
                    || (used_in > tenure
                        && self.selects_covered(used, publication, tenure, used_in))
            }
        })
    }

    /// Whether the member's uses ([`Member::served`]) and the covers at the
    /// hit ([`Member::covered`]) agree with `publication` taking hold in
    /// `tenure`.
    fn agrees(&self, publication: &Row, tenure: Tenure) -> bool {
        !self.served(publication, tenure) && !self.covered(publication, tenure)
    }

    /// Whether `publication` may take hold in `tenure` behind the drop.
    fn placed(&self, publication: &Row, tenure: Tenure) -> bool {
        !expired(publication.deadline, Some(ClockSample::Seconds(0)))
            && segments(self.live, publication, self.log)
                .is_some_and(|(low, high)| high > self.dropper && low == tenure)
            && self.sampled_in(publication, tenure)
    }

    /// Whether `activation`'s tenure holds the member before `bound`, a hit
    /// or a capture of that tenure, counting the publications and restores
    /// `kept` selects. A publication holds the member when it may take hold
    /// in that tenure ([`Member::placed`], [`Member::agrees`]) and some
    /// legal order places it
    /// before `bound`. A restore holds the member when some legal order
    /// places the restore before `bound` and its cut captured the member
    /// before the drop or carries
    /// it ([`Member::carried`]).
    /// Among the publications of the member's label, `held_while` counts the
    /// judgment's `landed` publication alone.
    ///
    /// # Errors
    ///
    /// `held_while` returns `SearchBound` when deciding whether the member
    /// is held requires an order search beyond its limit.
    fn held_while(
        &self,
        activation: &Activation,
        bound: &Row,
        kept: &dyn Fn(&Row) -> Result<bool, Inconclusive>,
    ) -> Result<bool, Inconclusive> {
        let tenure = activation.tenure;
        let until = bound.interval().1;
        let later = |held: &Row| precedes(self.live, bound, held, tenure, self.log);
        let publications = self.live.iter().filter(|publication| {
            self.landed
                .is_some_and(|landed| std::ptr::eq(**publication, landed))
                && self.agrees(publication, tenure)
                && !later(publication)
                && self.placed(publication, tenure)
        });
        let published = any_held(publications.map(|publication| kept(publication)));
        let (Some(cut), false) = (activation.cut, published == Ok(true)) else {
            return published;
        };
        let from_cut = |row: &&&Row, kind: ActionKind| {
            row.kind == kind && row.records_event() && row.cut == Some(cut) && self.names(row)
        };
        let restores = self.rows.iter().rev().filter(|restore| {
            from_cut(restore, ActionKind::Restore)
                && self.log.tag(restore) == tenure
                && restore.interval().0 < until
                && !later(restore)
        });
        let captures = self.rows.iter().filter(|capture| {
            from_cut(capture, ActionKind::Captured) && capture.responded < Some(activation.at)
        });
        let carried = |capture: &Row| {
            if capture.responded < Some(self.dropped) {
                Ok(true)
            } else {
                self.carried(capture)
            }
        };
        let restored = any_held(restores.map(|restore| kept(restore)));
        let captured = match restored {
            Ok(false) => Ok(false),
            _ => any_held(captures.map(|capture| carried(capture))),
        };
        let both = match (restored, captured) {
            (Ok(false), _) | (_, Ok(false)) => Ok(false),
            (Err(reason), _) | (_, Err(reason)) => Err(reason),
            (Ok(true), Ok(true)) => Ok(true),
        };
        any_held([published, both].into_iter())
    }

    /// `carried` checks whether the tenure that recorded `capture` activated behind the drop and held the member
    /// before `capture` responded.
    fn carried(&self, capture: &Row) -> Result<bool, Inconclusive> {
        let row = std::ptr::from_ref(capture) as usize;
        if let Some(&known) = self.carried.borrow().get(&row) {
            return known;
        }
        CARRIED_EVALUATIONS.with(|count| count.set(count.get() + 1));
        let carried = self.carries(capture);
        self.carried.borrow_mut().insert(row, carried);
        carried
    }

    fn carries(&self, capture: &Row) -> Result<bool, Inconclusive> {
        let tenure = self.log.tag(capture);
        let until = capture.interval().1;
        let ordered = |first: &Row, last: &Row| precedes(self.live, first, last, tenure, self.log);
        let removals: Vec<&Row> = (self.live.iter().copied())
            .filter(|removal| {
                self.removes(removal, tenure)
                    && (ordered(removal, capture) || self.filled_behind(removal, capture, tenure))
            })
            .collect();
        let kept = |hold: &Row| {
            let follows = removals.iter().all(|removal| ordered(removal, hold));
            if hold.kind != ActionKind::Restore || follows {
                return Ok(follows);
            }
            if removals.iter().any(|removal| ordered(hold, removal)) {
                return Ok(false);
            }
            self.supplied_ahead(hold, capture, &removals)
        };
        let recorders = self.log.activations().iter().filter(|recorder| {
            recorder.tenure == tenure && recorder.at > self.dropped && recorder.at.0 < until
        });
        any_held(recorders.map(|recorder| self.held_while(recorder, capture, &kept)))
    }

    /// Whether an acknowledged fill of the member's key orders the removal
    /// selected or observed by `eviction`, an `Evict` row or a visibility
    /// end by eviction recorded in `tenure`, before `capture`
    /// ([`Member::ahead_of_fill`]). An `Evict` row selects the label
    /// resident. A visibility end by eviction selects the label resident or
    /// observes an earlier removal, and the key model accepts the
    /// observation while a fill is current. When `eviction` records a
    /// visibility end by eviction, for each other removal of the member
    /// recorded in `tenure`, at least one condition must hold:
    /// [`precedes`] orders the removal after the visibility end, a restore
    /// resupplies the member between the removal and the visibility end
    /// ([`Member::resupplied`]), or [`Member::ahead_of_fill`] orders the
    /// removal before `capture` whenever that removal selects the member
    /// resident.
    fn filled_behind(&self, eviction: &Row, capture: &Row, tenure: Tenure) -> bool {
        let selects = |removal: &Row| {
            std::ptr::eq(removal, eviction)
                || !self.removes(removal, tenure)
                || precedes(self.live, eviction, removal, tenure, self.log)
                || self.resupplied(removal, eviction, tenure)
                || self.ahead_of_fill(removal, capture, tenure)
        };
        self.ahead_of_fill(eviction, capture, tenure)
            && (eviction.kind == ActionKind::Evict
                || self.live.iter().all(|removal| selects(removal)))
    }

    /// Whether `eviction`, a logical eviction recorded in `tenure`, takes
    /// effect before `capture` in every legal order in which `eviction`
    /// selects the member resident. The key model refuses a logical
    /// eviction of a resident label while a fill of the key is current.
    /// `eviction` takes effect before an acknowledged fill of the member's
    /// key in `tenure` when [`precedes`] orders `eviction` before each
    /// publication attempt of the fill and each invalidation that can clear
    /// the fill in `tenure`. The inference also requires [`precedes`] to
    /// order the fill before `capture`.
    fn ahead_of_fill(&self, eviction: &Row, capture: &Row, tenure: Tenure) -> bool {
        let key = self.entry.key();
        let ordered = |first: &Row, last: &Row| precedes(self.live, first, last, tenure, self.log);
        eviction.is_logical_eviction()
            && self.live.iter().any(|fill| {
                fill.kind == ActionKind::Fill
                    && fill.outcome == Some(Outcome::Acknowledged)
                    && fill.key() == key
                    && self.log.tag(fill) == tenure
                    && ordered(fill, capture)
                    && (self.live.iter())
                        .all(|row| !self.ends(fill, row, tenure) || ordered(eviction, row))
            })
    }

    /// The key model holds a fill current until its first publication
    /// attempt or until an unversioned invalidation of its key takes effect.
    /// An invalidation counts in `tenure` when it may take effect there
    /// ([`Member::effects`]), unless [`precedes`] orders it before `fill`.
    fn ends(&self, fill: &Row, row: &Row, tenure: Tenure) -> bool {
        match row.kind {
            ActionKind::Publish | ActionKind::Replace => {
                row.op == fill.op && row.label == fill.label
            }
            ActionKind::Invalidate => {
                row.key() == self.entry.key()
                    && row.covers.is_none_or(|cover| cover == Cover::All)
                    && self.effects(row).contains(&tenure)
                    && !precedes(self.live, row, fill, tenure, self.log)
            }
            _ => false,
        }
    }

    /// Whether some legal order of the member's restores and removals in
    /// `capture`'s tenure places every removal of `removals` ahead of the
    /// restore `hold`. A hit or an expired lookup of the member that
    /// [`precedes`] orders before the capture is a step of the order: it
    /// needs the member resident and preserves residency. Each order
    /// places every such lookup that precedes `hold`. A removal waits for
    /// a row when [`precedes`] orders the row before every end in at
    /// least one nonempty [`Member::awaited`] list. Lookups that [`precedes`]
    /// orders alike against each restore and each removal, and that the
    /// same removals wait for, share one step of the order. A restore that
    /// [`precedes`] orders after `capture` contributes zero steps toward the
    /// 128-step limit.
    ///
    /// # Errors
    ///
    /// `SearchBound` when the search's budget is spent or the order holds
    /// more than 128 steps, the capture among them.
    fn supplied_ahead(
        &self,
        hold: &Row,
        capture: &Row,
        removals: &[&Row],
    ) -> Result<bool, Inconclusive> {
        let tenure = self.log.tag(capture);
        let limit = ORDER_SEARCH_LIMIT.with(std::cell::Cell::get);
        let ordered = |first: &Row, last: &Row| precedes(self.live, first, last, tenure, self.log);
        let pick = |range: std::ops::Range<usize>, picked: &dyn Fn(usize) -> bool| {
            (range.filter(|&at| picked(at))).fold(0_u128, |mask, at| mask | 1 << at)
        };
        let restores = (self.rows.iter().copied()).filter(|row| {
            row.kind == ActionKind::Restore
                && row.records_event()
                && self.names(row)
                && self.log.tag(row) == tenure
                && !ordered(capture, row)
        });
        let mut rows: Vec<&Row> = restores.collect();
        let restored = rows.len();
        rows.extend(removals);
        let removed = rows.len();
        let Some(held) = (rows[..restored].iter()).position(|row| std::ptr::eq(*row, hold)) else {
            return Ok(false);
        };
        let width = u128::BITS as usize;
        if removed >= width {
            return Err(Inconclusive::SearchBound { limit });
        }
        let awaited: Vec<Vec<Vec<&Row>>> = (rows.iter())
            .map(|removal| {
                let mut fills = self.awaited(removal, tenure);
                fills.retain(|ends| !ends.is_empty());
                fills
            })
            .collect();
        let waits_for = |removal: usize, row: &Row| {
            (awaited[removal].iter()).any(|ends| ends.iter().all(|end| ordered(row, end)))
        };
        let alike = |lookup: &Row| {
            (
                pick(0..removed, &|step| ordered(rows[step], lookup)),
                pick(0..removed, &|step| ordered(lookup, rows[step])),
                pick(restored..removed, &|removal| waits_for(removal, lookup)),
            )
        };
        let mut classes = std::collections::HashSet::new();
        let lookups: Vec<&Row> = (self.live.iter().copied())
            .filter(|row| {
                row.kind == ActionKind::Lookup
                    && matches!(row.outcome, Some(Outcome::Hit | Outcome::Expired))
                    && self.names_hit(row)
                    && self.log.tag(row) == tenure
                    && ordered(row, capture)
                    && classes.insert(alike(row))
            })
            .collect();
        rows.extend(lookups);
        rows.push(capture);
        let captured = rows.len() - 1;
        if rows.len() > width {
            return Err(Inconclusive::SearchBound { limit });
        }
        let mut before = vec![0_u128; rows.len()];
        for (last, earlier) in before.iter_mut().enumerate() {
            for first in (0..rows.len()).filter(|&first| first != last) {
                if ordered(rows[first], rows[last]) {
                    *earlier |= 1 << first;
                }
            }
        }
        for through in 0..rows.len() {
            for last in 0..rows.len() {
                if before[last] >> through & 1 == 1 {
                    before[last] |= before[through];
                }
            }
        }
        let follows = |first: usize, last: usize| before[last] >> first & 1 == 1;
        let publications: Vec<&Row> = (self.live.iter().copied())
            .filter(|row| {
                self.landed.is_some_and(|landed| std::ptr::eq(*row, landed))
                    && self.placed(row, tenure)
                    && self.agrees(row, tenure)
            })
            .collect();
        let published = !publications.is_empty();
        let removing = pick(restored..removed, &|_| true);
        if pick(restored..removed, &|removal| follows(held, removal)) != 0 {
            return Ok(false);
        }
        let looked = pick(removed..captured, &|_| true);
        let ahead = pick(removed..captured, &|lookup| follows(lookup, held));
        let supplying = pick(0..restored, &|restore| !follows(captured, restore));
        let behind = pick(0..restored, &|restore| {
            restore == held || follows(held, restore)
        });
        let waits: Vec<u128> = (0..rows.len())
            .map(|at| {
                let waited = |other: usize| other != at && waits_for(at, rows[other]);
                let removal = (restored..removed).contains(&at);
                pick(0..rows.len(), &|other| removal && waited(other))
                    & (supplying | removing | looked)
            })
            .collect();
        let all = supplying | removing | looked;
        let sampled = |ended: &Row| -> Option<Vec<&Row>> {
            let expiry = ended.kind == ActionKind::VisibilityEnded
                && ended.cause == Some(VisibilityCause::Expiry);
            let mut samples = Vec::new();
            for publication in publications.iter().filter(|_| expiry) {
                for row in self.live {
                    match self.excuse(row, ended, publication, tenure) {
                        Some(Excuse::Cover) => return None,
                        Some(Excuse::Sample) => samples.push(*row),
                        Some(Excuse::Removal) | None => {}
                    }
                }
            }
            (expiry && published).then_some(samples)
        };
        let dated: Vec<u128> = (0..rows.len())
            .map(|at| {
                let removal = (restored..removed).contains(&at);
                let samples = removal.then(|| sampled(rows[at])).flatten();
                let behind = |other: usize| {
                    (samples.iter().flatten()).all(|sample| ordered(rows[other], sample))
                };
                let lapsing = pick(0..captured, &|other| samples.is_some() && behind(other));
                waits[at] | (lapsing & all)
            })
            .collect();
        let (absent, resident): (&[Residency], &[Residency]) = if published {
            (
                &[Residency::Held, Residency::Unheld],
                &[Residency::Held, Residency::Start],
            )
        } else {
            (&[Residency::Unheld], &[Residency::Start])
        };
        let mut budget = SearchBudget::new(limit);
        let mut some =
            |steps: u128, goal: u128, starts: &[Residency]| -> Result<bool, Inconclusive> {
                for &start in starts {
                    let waits = if start == Residency::Held {
                        &dated
                    } else {
                        &waits
                    };
                    if fits(&rows, (&before, waits), (steps, goal), start, &mut budget)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            };
        let starts = if some(all, removing | looked, absent)? {
            absent
        } else {
            resident
        };
        some(all & !behind, removing | ahead, starts)
    }

    fn awaited(&self, removal: &Row, tenure: Tenure) -> Vec<Vec<&Row>> {
        let eviction = removal;
        if !eviction.is_logical_eviction() {
            return Vec::new();
        }
        let key = self.entry.key();
        let ordered = |first: &Row, last: &Row| precedes(self.live, first, last, tenure, self.log);
        let current = self.live.iter().filter(|fill| {
            fill.kind == ActionKind::Fill
                && fill.outcome == Some(Outcome::Acknowledged)
                && fill.key() == key
                && self.log.tag(fill) == tenure
                && ordered(fill, eviction)
        });
        let ends = current.map(|fill| -> Vec<&Row> {
            (self.live.iter().copied())
                .filter(|end| {
                    self.ends(fill, end, tenure)
                        && !(end.kind == ActionKind::Invalidate && ordered(eviction, end))
                })
                .collect()
        });
        ends.collect()
    }
}

/// `KeySearch` tests whether a key's operations admit a legal order under
/// the supplied constraints.
pub(crate) type KeySearch<'s> = &'s mut dyn FnMut(
    KeyId,
    &[&Row],
    ConstraintsOf<'_>,
    Start,
) -> Result<Result<(), Violation>, Inconclusive>;

fn lands_alone(
    live: &[&Row],
    log: &ActivationLog,
    publication: &Row,
    search: KeySearch<'_>,
) -> Result<bool, Inconclusive> {
    let Some(key) = publication.key() else {
        return Ok(false);
    };
    let derived = Derived::of(live, log);
    let ops = key_ops(live, &derived, key);
    let constrain = |ops: &[&Row]| {
        let mut constraints = constraints(live, ops, log);
        for (op, constraint) in ops.iter().zip(&mut constraints) {
            let rival = matches!(op.kind, ActionKind::Publish | ActionKind::Replace)
                && op.label == publication.label
                && !std::ptr::eq(*op, publication);
            if rival {
                constraint.landings.clear();
            }
        }
        constraints
    };
    let judged = derived.judged(&ops, |ops| search(key, ops, &constrain, Start::Fresh))?;
    Ok(judged.is_ok())
}

fn revived(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    dropped: &Activation,
    at: Ordinal,
    bound: &std::cell::Cell<Option<Inconclusive>>,
    search: KeySearch<'_>,
) -> Option<Violation> {
    let cut = dropped.cut?;
    let captured: Vec<&Row> = rows
        .iter()
        .copied()
        .filter(|row| {
            row.kind == ActionKind::Captured
                && row.records_event()
                && row.cut == Some(cut)
                && row.responded < Some(at)
        })
        .collect();
    let tenure = activation.tenure;
    let live: Vec<&Row> = rows
        .iter()
        .copied()
        .filter(|row| !row.evidence.is_recovery())
        .collect();
    let hit = live.iter().find(|hit| {
        let served = hit.kind == ActionKind::Lookup && hit.outcome == Some(Outcome::Hit);
        served
            && log.tag(hit) == tenure
            && captured.iter().any(|entry| {
                let named = |row: &Row| row.key() == entry.key() && row.label == entry.label;
                hit.acquired_key() == entry.key() && hit.label == entry.label && {
                    let publications = live.iter().copied().filter(|row| {
                        matches!(row.kind, ActionKind::Publish | ActionKind::Replace)
                            && named(row)
                            && segments(&live, row, log)
                                .is_some_and(|(_, high)| high > dropped.tenure)
                    });
                    let landings = std::iter::once(None).chain(publications.map(Some));
                    let held = any_held(landings.map(|landed| {
                        let member = Member {
                            rows,
                            live: &live,
                            log,
                            entry,
                            dropper: dropped.tenure,
                            dropped: at,
                            hit,
                            serving: tenure,
                            landed,
                            carried: Default::default(),
                        };
                        match (member.held(activation, hit), landed) {
                            (Ok(true), Some(publication)) => {
                                lands_alone(&live, log, publication, &mut *search)
                            }
                            (held, _) => held,
                        }
                    }));
                    !held.unwrap_or_else(|reason| {
                        bound.set(Some(reason));
                        true
                    })
                }
            })
    })?;
    Some(fail(hit.op, rule!(EXCLUSION_REVIVED)))
}

/// `judge_revived` fails `activation` with the first [`revived`] violation
/// against an earlier activation, for each one whose tenure dropped its cut
/// ([`dropped_by`]).
fn judge_revived(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    drops: &[(&Activation, Ordinal)],
    bound: &std::cell::Cell<Option<Inconclusive>>,
    search: KeySearch<'_>,
) -> Result<(), Violation> {
    let served = (drops.iter())
        .filter(|(dropper, _)| dropper.at < activation.at)
        .find_map(|&(dropper, at)| {
            revived(rows, log, activation, dropper, at, bound, &mut *search)
        });
    served.map_or(Ok(()), Err)
}

/// The retained set of `activation`: the labelled entries its cut captured
/// before it that its tenure must restore ([`Owed::Restore`]). An activation
/// naming no cut retains nothing, and none retains a live-only entry.
/// A drop that [`dropped_by`] identifies within the activation's span releases the activating tenure from restoring the cut's entries.
pub(super) fn retained_set<'r>(
    rows: &[&'r Row],
    log: &ActivationLog,
    activation: &Activation,
) -> Vec<&'r Row> {
    let Some(cut) = activation.cut else {
        return Vec::new();
    };
    if dropped_by(rows, log, activation).is_some() {
        return Vec::new();
    }
    required_set(rows, log, activation, cut)
}

/// The number of entries `activation`'s cut captured before it, where the activation's own tenure dropped that cut ([`dropped_by`]): the entries the drop gave up at the activation, which [`retained_set`] leaves out whole. 0 for an activation that names no cut and for one whose tenure did not drop its cut.
/// The count is of the captured entries, each of which names its label. An entry counts once, by its key and label, however many capture rows of the cut name it, and two labels of one key count as two. An entry counts whether or not an effect below the activated tenure had removed it from the set the tenure would have had to restore. A capture of the cut recorded behind the activation does not count, though [`revived`] reads the dropped cut's entries up to the drop.
pub(super) fn dropped_count(rows: &[&Row], log: &ActivationLog, activation: &Activation) -> u32 {
    let Some(cut) = activation.cut else {
        return 0;
    };
    if dropped_by(rows, log, activation).is_none() {
        return 0;
    }
    let entries: std::collections::HashSet<_> = captured_in(rows, activation, cut)
        .into_iter()
        .map(|entry| (entry.key(), entry.label))
        .collect();
    entries.len() as u32
}

fn required_set<'r>(
    rows: &[&'r Row],
    log: &ActivationLog,
    activation: &Activation,
    cut: CutId,
) -> Vec<&'r Row> {
    let live: Vec<&Row> = rows
        .iter()
        .copied()
        .filter(|row| !row.evidence.is_recovery())
        .collect();
    captured_in(rows, activation, cut)
        .into_iter()
        .filter(|entry| {
            entry.label.is_some() && owed(&live, log, activation, entry) == Owed::Restore
        })
        .collect()
}

/// The labelled entries `activation`'s cut captured that leave `retained`,
/// the retained set of `activation` over `rows`, only through a
/// publication, replacement or invalidation whose outcome is unknown, in
/// capture order: with every such cancelled or timed-out row removed, the
/// set keeps them. A history that holds no such row has no such entry.
/// A cancelled or timed-out publication or replacement of a captured entry's
/// own label stays among the rows: the capture shows that a publication of
/// that label landed, and the publication's version decides which interval
/// invalidations cover the entry.
pub(super) fn excluded_by_unknown<'r>(
    rows: &[&'r Row],
    log: &ActivationLog,
    activation: &Activation,
    retained: &[&'r Row],
) -> Vec<&'r Row> {
    let Some(cut) = activation.cut else {
        return Vec::new();
    };
    if !rows.iter().any(|row| row.pending_effect()) {
        return Vec::new();
    }
    let captured = captured_in(rows, activation, cut);
    let own = |row: &Row| {
        matches!(row.kind, ActionKind::Publish | ActionKind::Replace)
            && captured
                .iter()
                .any(|entry| entry.key() == row.key() && entry.label == row.label)
    };
    let known: Vec<&Row> = rows
        .iter()
        .copied()
        .filter(|row| !row.pending_effect() || own(row))
        .collect();
    retained_set(&known, log, activation)
        .into_iter()
        .filter(|entry| !retained.iter().any(|kept| std::ptr::eq(*kept, *entry)))
        .collect()
}

pub(crate) fn judge_retention(
    rows: &[&Row],
    log: &ActivationLog,
    activations: &mut Activations,
    search: KeySearch<'_>,
) -> Result<Option<Inconclusive>, Violation> {
    let drops: Vec<(&Activation, Ordinal)> = (log.activations().iter())
        .filter_map(|activation| Some((activation, dropped_by(rows, log, activation)?)))
        .collect();
    let bound = std::cell::Cell::new(None);
    for activation in log.activations() {
        let Some(op) = activation.op else {
            continue;
        };
        let Some(cut) = activation.cut else {
            judge_revived(rows, log, activation, &drops, &bound, &mut *search)?;
            judge_cold_start(rows, log, activation, op, &drops)?;
            continue;
        };
        let retired = (drops.iter())
            .any(|(dropper, _)| dropper.at < activation.at && dropper.cut == Some(cut));
        if retired {
            return Err(fail(
                op,
                rule!("host loss activated a cut no capture recorded"),
            ));
        }
        judge_revived(rows, log, activation, &drops, &bound, &mut *search)?;
        let captured = captured_in(rows, activation, cut);
        if captured.is_empty() && !recorded_before(rows, activation, cut) {
            judge_cold_start(rows, log, activation, op, &drops)?;
        }
        let retained = if drops.iter().any(|(dropper, _)| dropper.at == activation.at) {
            Vec::new()
        } else {
            required_set(rows, log, activation, cut)
        };
        judge_cut(
            rows,
            log,
            activation,
            cut,
            &captured,
            &retained,
            activations,
        )?;
    }
    Ok(bound.get())
}

/// After a capture, `judge_cold_start` rejects an activation that names no cut or names a cut with neither a matching capture nor a prior cut record. Whole-volume damage recorded at or below `activation`'s tenure, after the latest capture before `activation` and before the first lookup `activation`'s tenure answers, admits either case. For `activation.cut == None`, [`behind_drop`] can also admit the cold start.
fn judge_cold_start(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    op: OpId,
    drops: &[(&Activation, Ordinal)],
) -> Result<(), Violation> {
    let Some(captured) = captured_before(rows, activation) else {
        return Ok(());
    };
    let dropped = match activation.cut {
        None => behind_drop(rows, log, activation, drops),
        Some(_) => None,
    };
    let whole_volume = |row: &Row, _: &[&Row]| row.damaged_unit.is_none();
    if dropped.is_some()
        || damaged_before_serving(rows, log, activation, Some(captured), whole_volume)
    {
        return Ok(());
    }
    Err(fail(
        op,
        if activation.cut.is_some() {
            rule!("host loss activated a cut no capture recorded")
        } else {
            rule!("host loss replaced a retained cut with a cold start")
        },
    ))
}

/// Judges `captured`, the entries `cut` captured before `activation`,
/// against the restores of `activation`'s tenure from `cut`: each entry of
/// `retained` is restored, or its loss is accounted to damage ([`damages`]),
/// and no restore names an entry the cut
/// never captured or a captured live-only entry ([`Owed::Omission`]). A hit
/// or an expired lookup in the tenure of a captured live-only entry's key
/// and label fails as a restore of it when no publication of them that may
/// take hold in that tenure was invoked before the lookup's response: only
/// the cut's member explains the answer.
fn judge_cut(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    cut: CutId,
    captured: &[&Row],
    retained: &[&Row],
    activations: &mut Activations,
) -> Result<(), Violation> {
    let tenure = activation.tenure;
    let in_tenure = |kind: ActionKind| {
        rows.iter()
            .copied()
            .filter(move |row| row.kind == kind && row.records_event() && log.tag(row) == tenure)
    };
    let restores: Vec<&Row> = in_tenure(ActionKind::Restore)
        .filter(|row| row.cut == Some(cut))
        .collect();
    let first_restore = restores.iter().filter_map(|row| row.responded).min();
    let refused = refusals(rows, log, activation);
    for entry in retained {
        let named = |row: &&Row| row.key() == entry.key() && row.label == entry.label;
        let damaged = damaged_before_serving(rows, log, activation, entry.responded, |row, all| {
            row.damaged_unit.is_none() || damages(rows, log, activation, &refused, row, all, entry)
        });
        if !restores.iter().any(named) && !damaged {
            let stale = in_tenure(ActionKind::Evict)
                .chain(in_tenure(ActionKind::VisibilityEnded))
                .any(|row| {
                    row.is_logical_eviction()
                        && named(&row)
                        && first_restore.is_none_or(|first| row.responded < Some(first))
                });
            return Err(fail(
                entry.op,
                if stale {
                    rule!("a recovery-time stale refusal stood in for a recorded eviction")
                } else {
                    rule!("a retained entry outside every damage set was lost on host loss")
                },
            ));
        }
        activations.activate(Obligation::Restart);
    }
    if let Some(restore) = restores.iter().find(|restore| {
        !captured
            .iter()
            .any(|entry| entry.key() == restore.key() && entry.label == restore.label)
    }) {
        return Err(fail(
            restore.op,
            rule!("a recovery restored an entry its cut never captured"),
        ));
    }
    // Every restore left names an entry the cut captured.
    let live: Vec<&Row> = rows
        .iter()
        .copied()
        .filter(|row| !row.evidence.is_recovery())
        .collect();
    // A fast path that changes no verdict: `owed` gives an omission only
    // beside a witnessed publication of the entry's key and label.
    let witnessed = |entry: &Row| {
        live.iter().any(|row| {
            row.provider.is_some() && row.key() == entry.key() && row.label == entry.label
        })
    };
    let live_only: Vec<&Row> = captured
        .iter()
        .copied()
        .filter(|entry| witnessed(entry) && owed(&live, log, activation, entry) == Owed::Omission)
        .collect();
    let restored = restores.iter().copied().find(|restore| {
        live_only
            .iter()
            .any(|entry| entry.key() == restore.key() && entry.label == restore.label)
    });
    let read = || {
        live.iter().copied().find(|hit| {
            hit.kind == ActionKind::Lookup
                && matches!(hit.outcome, Some(Outcome::Hit | Outcome::Expired))
                && log.tag(hit) == tenure
                && live_only.iter().any(|entry| {
                    hit.acquired_key() == entry.key()
                        && hit.label == entry.label
                        && publications(&live, log, entry)
                            .iter()
                            .all(|&(row, segment)| {
                                segment != tenure || hit.interval().1 <= row.interval().0
                            })
                })
        })
    };
    if let Some(row) = restored.or_else(read) {
        return Err(fail(row.op, rule!("a recovery restored a live-only entry")));
    }
    Ok(())
}
