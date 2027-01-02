//! Retained sets across host loss. An activation that names a cut recovers the
//! entries that the cut captured ahead of it, and its retained set holds those
//! that it has to restore.
//!
//! # One question for each key
//!
//! Is there one legal order of the key's operations and of the captures of its
//! labels in which every activation finds what it owes, and every restore, use
//! and end finds what it names? [`Orders`] asks it by one search, the key
//! search's own over a state that holds what each activation reads
//! ([the module](super::retention_order)). A key that some such order bears out
//! passes, and one that none does fails. The rules of an order, beside those of
//! [the key model](super::key_model):
//!
//! - A label lands once in a history, in whichever tenure. A removal or a cover of
//!   its entry does not free it.
//! - A capture is an operation at its row's place. It shows that its label landed
//!   and no more: an end or a cover of the entry, acknowledged or not, may stand
//!   ahead of it, since the pass that writes the capture read the entry's table row
//!   earlier. Such an end takes nothing out of the cut, and such a cover takes the
//!   entry out.
//! - An attempt of unknown outcome does not land behind a capture row of its label
//!   that records its event, whatever holds it there: its invocation, a clock
//!   sample or another row. The rule on dropped cuts and the key search read no
//!   capture. The capture counts into whichever cut it is recorded, and it bars no
//!   acknowledged publication.
//! - A captured entry whose label landed below the activated tenure without the
//!   script's provider witness
//!   ([`UntrustedReading`](super::ids::UntrustedReading)) is a member, unless an
//!   effect took it out: a landing of the key's other label behind it, below that
//!   tenure; an expiry, an eviction or a visibility end of any cause behind the
//!   capture and ahead of the activation that no later restore undid; or a cover of
//!   it, below that tenure, or in it where the tenure does not restore the entry. One
//!   that the tenure acknowledged accounts for the omission only where it was sent ahead
//!   of the tenure's activation, which is recorded behind the end of the tenure's load:
//!   one that was sent behind it gives no excuse, since it took nothing from what the
//!   load had left out, wherever its answer stands. Each attempt is asked by itself. One
//!   that nobody answered can account for the omission wherever it was sent, in an order
//!   where it lands. Each that lands covers the entry for every later operation and
//!   every later activation all the same. A
//!   visibility end of an entry that an earlier row took out reports that removal
//!   and makes none.
//! - Each capture row of the cut is a member of its own. An end behind one takes
//!   nothing from a later one, and a cover takes the entry out for each.
//! - A capture is bound to the landing at its place, and an acknowledgment behind it
//!   is no origin of it. Where a capture stands ahead of every landing of its label,
//!   no order explains the entry. It is a member as well, since the cut holds it, and
//!   no effect takes it out.
//! - The tenure restores each member from the cut, unless recorded damage accounts
//!   for its loss ([`damages`]), or the rows record ahead of the activation that the
//!   entry was removed ([`removed`]) and the tenure left it out. A live lookup of the
//!   tenure that finds the entry, a hit or an expired one, shows that the tenure held
//!   it, as an end of the entry there does. A miss shows nothing, whatever label it
//!   names. Such a removal is no damage, and the capture keeps its place in the order.
//!   A member that the tenure evicts ahead of its first restore from the cut is a stale
//!   refusal standing in for a recorded eviction.
//! - So an invalidation can account for one omission in two ways, and one of the two has
//!   to do it alone. The recorded removal answers first: the rows decide it ahead of
//!   the search, and it holds in every order. It asks for an exclusion that is evidence
//!   of the judged load and for an attempt that nobody answered and that was sent ahead
//!   of the activation, whatever versions that attempt names. A cover answers behind it,
//!   in each order by its own place and its own versions, and asks for no fact. An
//!   exclusion lends nothing to an acknowledged attempt that was sent behind the
//!   activation or that spares the entry's version, and such an attempt makes no
//!   exclusion a removal.
//! - An entry whose landing carries the witness is live-only: its provider read
//!   untrusted, so the publication stored no portable expiry and no load can honor
//!   its deadline. The tenure leaves it out. A restore, a hit, an expired lookup or
//!   an end of it there fails, whether or not the cut captured it, but for an
//!   eviction ahead of the tenure's first restore from its cut, which is the
//!   recovery's refusal of the entry.
//! - A restore names an entry that its cut captured and that landed below the
//!   tenure.
//!
//! The omission of a member has to be right under each landing that the cut may
//! hold. So where an order that only loses entries gives an entry a landing without
//! the witness, some order with that landing has to break no rule.
//!
//! The search reads the orders twice at the most for each reading of a sample, and the
//! two are one search: the second pass reads every order, and the first is its early end
//! at an order that settles the key. Almost every key ends there.
//!
//! A failure names the row that breaks the rule in the order that gets furthest; a
//! loss stands at the activation and names the capture. No rule reads a place in
//! the list of stored rows, since [`check`](super::checker::check) orders them by
//! their response ordinals, which admission holds apart.
//!
//! A search takes [`SEARCH_BOUND`](super::bounds::SEARCH_BOUND) steps over at most 128
//! operations and 128 activations. The key's operations and captures count among the
//! first, and so does each later activation that a row of an earlier tenure is open
//! across, once for each such tenure. A search that stops at a bound gives that reason
//! and never a pass. Any proved violation stands ahead of it: one of another key, of a
//! tenure's start, or of the same key by the search of its live rows alone.
//!
//! An end by expiry stands on a second that its tenure is known to have read
//! and that it can have read in the order: where the order takes an operation behind the
//! end, and that one comes ahead of a sample, the end has not read the sample. Where a
//! later second rests on a sample that two tenures could hold, the key is judged without
//! that sample and with it. It passes or fails where both readings do, and where they
//! part that sample is the reason.
//!
//! Two keys are judged apart, each by an order of its own rows. An order reads the other
//! key's clock samples alone. The seconds of one tenure are read from one clock that does
//! not go back, so an operation that is requested behind a reply stands at no less than the
//! second which that reply read. Each tenure has a clock of its own, so a sample of another
//! tenure binds nothing. An end by expiry can have read a sample that is open beside it. It
//! takes the least second that explains it, and what stands behind it stands at no less. An
//! acknowledged publication is held to its deadline by the samples whose tenure their own
//! rows record. A key that no capture and no recovered cut reaches is judged by the key
//! search alone. That search gives an end by expiry no sample of the other key that is still
//! open at the end's answer, so there such an end can fail wrongly.
//!
//! # What a recorder has to keep
//!
//! In every tenure, an upload that can take hold behind a removal or a cover of the
//! same content, whether or not a row records it, carries a label and bytes of its
//! own. A history that keeps one label for two such uploads can fail wrongly where
//! the second one landed, and can pass wrongly. Such a failure alone is no ground to
//! change product code. What no row records, as a removal that the recorder did not
//! see, the check cannot judge.
//!
//! So a right omission can fail as a loss. An owner removes an entry below the interval
//! of an invalidation as well, and a saturated coverage page excludes each key that lies
//! on it, whatever versions its invalidations named. The key model covers an entry by
//! the interval alone. A recorder that reads such a page behind the successor's fence, or
//! a removal that the load applied, records an exclusion of the entry ahead of the
//! activation and under its evidence, and the invalidation of the entry's own key that
//! nobody answered. With both rows the omission passes ([`removed`]). Without one of them
//! an entry whose version no interval holds is a loss here where it is otherwise owed and
//! no damage accounts for it, though the cache left it out rightly.
//!
//! # Starts, drops and damage
//!
//! A row whose outcome carries no information records no removal, restore,
//! capture, cut, damage or activation.
//! A cut record before an activation records that the activated cut
//! exists, whatever entries it holds: the activation's retained set is what
//! that cut captured, which may be nothing. A cut record is no capture: it
//! names no entry, so a cold start after cut records alone replaces no
//! retained cut.
//! After a capture, `judge_cold_start` rejects an activation that names no cut or names a cut with neither a matching capture nor a prior cut record, even when every later lookup misses. Whole-volume damage recorded in the scope of the activation's row, at or below the activation's tenure, after the latest capture before the activation and before the first lookup the activation's tenure answers, admits either case. For an activation that names no cut, [`behind_drop`] can also admit the cold start.
//!
//! A unit has its number on one device alone, and the loss of a whole volume is that of one device. So a damage row
//! counts for an activation in
//! the scope of its row, whatever it names ([`damaged_before`]). A row that is still open at the bound of its judge
//! excuses nothing, and each judge asks its own. This check's bound is the tenure's first answered lookup, whatever key it
//! asks for, one of the recovery ledger among them. The account of served entries, which runs behind it, bounds the damage
//! on a member's own units by the first live answer to the member's own key, or to any key where its own got none
//! ([`preserved`](super::preservation::preserved)).
//!
//! A damage row on an entry's own units excuses an entry that the load left out where the load can have met the
//! damage: its row begins ahead of the activation, which is recorded behind the end of the load. The place of the row is
//! all that
//! tells a fault ahead of the load's end from one behind it. So a recorder begins the row of a fault that the load met
//! ahead of the activation: one that it writes late reads as a fault behind the load, and the entry as lost. The row of
//! a read that lied to the load ends behind the activation and carries its tenure, since the lie explains nothing of an
//! earlier one. Of an entry that the tenure restored, a fault behind the load explains that no lookup served it where it
//! fell on the payload unit, which a delivery reads. The row unit served the load alone.
//!
//! A damage row naming one of an entry's units stops
//! excusing the entry once a read behind the row must have read that unit
//! whole. Where the row unit and the payload unit bear one number, a read of
//! either does. A restore of the entry reads the row unit. It counts where it
//! names the judged cut and began behind the row, where it answered before the
//! judged activation or belongs to its tenure, and where the captures of the
//! entry by that cut ahead of
//! the restoring tenure's activation name the damaged row unit. Such a restore
//! of another entry counts as well, where the captures of that one by the cut on the device of the row name the
//! damaged unit alone, where the restoring tenure's activation stands in the scope of the row, and where the row begins
//! ahead of that activation: a load reads a unit whole or fails
//! it whole, and its reads end ahead of its activation. A complete
//! delivery before the judged activation reads the payload unit. It counts
//! where its lookup comes behind the row and each copy that can have
//! supplied the answer stands on the damaged payload unit ([`damages`]). A row
//! naming the whole volume is never retired.
//! No restore row and no delivery row names a unit, so the captures alone
//! tell which unit either read. A row unit is a unit of its cut's checkpoint:
//! a restore from another cut read another unit, whatever its number. A cut
//! that captured the entry on two units leaves open which of them was read.
//! Of two row units or more the restore read one, so the captures that the
//! judged order holds the activation to are judged together: it retires nothing
//! where it may have read one whose captures all stay excused by damage on their own units. Of two payload
//! units a delivery retires nothing.
//!
//! [`dropped_by`] counts a `Dropped` row that records its event as the drop of an activation's cut when the row carries that activation's tenure and cut, a `load_cause` of `LoadCause::Saved` or `LoadCause::Limit`, and a response ordinal after that activation and before the next activation, if there is one.
//! [`dropped_by`] returns `None` for an activation whose tenure used its cut ([`uses_cut`]) by a row that carries information: a restore from the activation's cut, a live lookup, eviction, expiry, visibility end, publication, replacement or invalidation, or an acknowledged live fill.
//! The retained set of an activation whose drop [`dropped_by`] counts is empty: the drop releases that activation's tenure from restoring the dropped cut's entries.
//! A label that the dropped cut captured ahead of the drop is held in a later tenure by a row alone: a publication that lands there, or a restore from a cut that captured the label ahead of the drop or in a tenure that held it since. Each counted drop of a cut that held the label asks this anew, and of a cut that captured the label more than once, one capture has to answer all of them. A tenure at or below the one that dropped the cut holds nothing since, so a capture that it records behind the drop hands nothing on. A hit of the label there that no order of the key supplies so fails as the revival of a recovery-safe exclusion ([`Orders`]). An end or an expired lookup of it in a tenure that held it by no row shows that the tenure held it all the same and is no failure by itself, and the orders that need the fewest such rows decide the key. No capture of such a label bars an attempt of a tenure above the one that dropped the cut. At and below that tenure the drop changes nothing.
//! [`dropped_count`] gives the number of entries that cut captured before the activation, each key and label once however many capture rows of the cut name it, and 0 for an activation whose tenure did not drop its cut. A capture of the cut recorded after the activation does not count, though the rule on a later hit reads the dropped cut's entries up to the drop.
//! [`behind_drop`] admits a cold start naming no cut when [`dropped_by`] counts a drop for the latest earlier activation naming a cut.
//! A recorded capture or cut record ends that admission if its response ordinal falls strictly between the drop ordinal and the judged cold start's activation ordinal.
//! [`judge_retention`] fails an activation with "host loss activated a cut no capture recorded" when the activation names a cut that [`dropped_by`] counts as dropped for an earlier activation.
//!
//! A `LoadRefused` row records that a tenure's load of the cut refused whole on a damaged journal history, and names
//! the device unit of one journal block that the load read. It
//! excuses no entry by itself: a damage row that names the unit does, where both stand in the scope of the
//! activation's row, and where the damage row begins ahead of the activation, as the load has to have met that damage
//! too, and ends behind the entry's capture, ahead of the tenure's first answered lookup and of the activation's first
//! refusal row, whatever its scope, with which the load had ended ([`refused_on_damage`]). It excuses each such member of that activation's
//! retained set while the tenure made no use of the cut, and a refusal row counts between its activation and the next
//! one alone ([`refusals`]).
//! No restore retires a damage row here: the row's writer names a block only for damage recorded behind the cut's
//! record and the last restore from the cut. The rows do not tell which block failed the load's checks, so the pair
//! accounts for the refusal and proves no cause. The members stay in the retained set and the cut stays
//! live, so a later activation of the cut owes its restores. A refusal with no damage row on its unit excuses nothing,
//! and damage on a unit that no refusal names excuses only the entries on that unit.
//!
//! Three histories pass here whose loss no fault explains, since no row tells them from a right one:
//!
//! - A repair. The cut captures an entry on unit 10, a fault of unit 10 is recorded, the unit's bytes are put back, and
//!   the load leaves the entry out. No row says that the bytes were put back, so the fault still excuses the entry.
//! - Two devices under one cut. Device 8 captures an entry on unit 10, a fault of unit 10 of device 7 is recorded, and
//!   a load of device 7 leaves the entry out. A capture joins a cut by its number alone, so it says that the entry
//!   stands on device 7's unit 10 as well.
//! - A restore that read one of two units. The cut captures entries K and J on unit 10 and on unit 11 each, faults of
//!   both units are recorded, and the load restores J and leaves K out. Whichever unit gave J was whole and held K as
//!   well. No row says which one it was, so the restore clears neither, and the two faults excuse K.
//!
//! Four right histories fail:
//!
//! - An entry captured behind the damage that refuses its cut. The cut captures one entry, a fault of journal block 20 is
//!   recorded, the cut captures a second entry, whose record stands in another block, and the load refuses the whole cut
//!   with a row for block 20. The one refusal leaves the second entry out as well, and the entry reads as lost. A
//!   restore or a later write can have shown block 20 whole between the fault and that capture, and the refusal row does
//!   not say that the block was bad when the load read it, so the fault answers for no later capture.
//! - A restore that is recorded late. The cut captures an entry on unit 10, a first load restores
//!   it, and a fault of unit 10 falls between that load's activation and the restore row. A second load leaves the entry
//!   out, as it has to. The restore row reads as a read behind the fault, though the first load read the unit ahead of
//!   its activation, and the entry as lost. An entry's own restore counts from its own start in both judges, and the
//!   standing histories of a restore behind a fault rest on that. The takeover harness writes every
//!   restore of a load in the call that writes its activation, with the damage of the load's own lies alone between
//!   them, so no later fault stands ahead of one. In the harness's note of a load, and where it judges two key groups
//!   together, another entry's late restore is taken by the place of its row as well. In the note it clears a fault
//!   that its load never met, and beside a group that holds such a restore no other group is judged for that unit.
//! - A fault that begins inside a load. The cut captures two entries on unit 10, and a first load reads the unit whole.
//!   A fault of the unit at rest begins behind that read and ahead of the load's activation, and its row closes between
//!   the load's restores of the two entries. A second load leaves the first entry out, as it has to. The restore of the
//!   other entry began behind the row's end, and the row began ahead of the first load's activation, so that restore
//!   counts as a read behind the fault, and the first entry reads as lost. The takeover harness writes no such history:
//!   it stops a tenure whose history gains a unit's damage row while its load is open.
//! - A restore on another device. The cut captures an entry on unit 10, a fault of unit 10 of device 7 is recorded, and
//!   a load of device 8 restores the entry from its own unit 10. The next load, of device 7, leaves the entry out, as it
//!   has to. An entry's own restore retires the fault whatever device its load read, and the entry reads as lost.

use super::action::ActionKind;
use super::bounds::SearchBudget;
use super::candidates::{Derived, key_ops, placements, searched_keys};
use super::evidence::Scope;
use super::history::History;
use super::ids::{CutId, KeyId, OpId, Ordinal, Tenure};
use super::key_model::expired;
use super::obligation::Obligation;
use super::outcome::{LoadCause, Outcome};
use super::preservation::removed;
use super::retention_order::{Claim, Dropped, Failure, Kept, Member, Orders, orders};
use super::row::Row;
use super::tenure::{Activation, ActivationLog};
use super::verdict::{Activations, Inconclusive, RuleText, Violation};

const fn fail(op: OpId, rule: RuleText) -> Violation {
    Violation {
        obligation: Obligation::Restart,
        op,
        rule,
    }
}

/// Whether every legal order places `first` before `last` when both take
/// effect in `segment`: real time or the segment's clock orders them
/// directly, or orders each around one operation of that clock domain.
pub(super) fn precedes(
    rows: &[&Row],
    first: &Row,
    last: &Row,
    segment: Tenure,
    log: &ActivationLog,
) -> bool {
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

/// The response ordinal of the latest capture recorded before `activation`.
/// A cut record is no capture: it names no entry a cold start could lose.
fn captured_before(rows: &[&Row], activation: &Activation) -> Option<Ordinal> {
    rows.iter()
        .filter(|row| row.kind == ActionKind::Captured && row.records_event())
        .filter_map(|row| row.responded)
        .filter(|&responded| responded < activation.at)
        .max()
}

/// What `activation`'s row was recorded under: a hypothesis, or a qualified
/// profile and the identity of the device that the load read.
pub(super) fn scope_of(rows: &[&Row], activation: &Activation) -> Option<Scope> {
    let activated =
        |row: &&&Row| row.kind == ActionKind::Restart && row.responded == Some(activation.at);
    rows.iter().find(activated)?.evidence.scope()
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
/// in the scope of `activation`'s row, at or below its tenure, and before `serving`; a `serving` of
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
    let device = scope_of(rows, activation);
    let bounded = rows.iter().copied().filter(|row| {
        row.kind == ActionKind::Damaged
            && row.records_event()
            && row.evidence.scope() == device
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
/// judged. It does where it names the entry's row unit or payload unit, the
/// load can have met it and nothing retired it.
///
/// The load can have met it where its row begins ahead of the activation,
/// whose row is recorded behind the end of the load. A fault behind
/// the activation explains nothing that the load left out. It does explain
/// that no lookup served an entry that the tenure restored, where it names the
/// payload unit, which a delivery reads.
///
/// A read behind the damage row that must have read the named unit whole
/// retires it, and where the two units bear one number a read of either does:
///
/// - for the row unit, a restore of the entry from the activation's cut
///   that began after the row and answered before the activation, or that
///   began after the row in its tenure, and whose captures name the unit,
///   alone or beside others judged with it;
/// - for the row unit as well, such a restore of whatever entry whose captures
///   by the cut in the scope of the damage row name that unit and no other, where the restoring tenure's
///   activation stands in that scope too and the row begins ahead
///   of it, since that load's reads had ended there: a load reads a unit whole or fails
///   it whole, so it read the row of each entry there;
/// - for the payload unit, a complete delivery of the entry's label that
///   responded before the activation and whose lookup comes after the row,
///   where each copy that can have supplied the answer stands on the unit.
///
/// Captures on more than one row unit leave open which of them the restore
/// read, so they are judged together, against `bounded`, the damage rows that
/// can excuse a loss at the activation. Were a row unit the one that the
/// restore read, a capture on that unit would stay excused only by a row
/// behind the capture that names the row unit behind the restore's start, or
/// the payload unit with no delivery to retire it, or the whole volume, which the
/// account of preservation leaves out of `bounded`. The damage that the
/// activation's load refused the whole cut on ([`refused_on_damage`]) keeps no
/// capture excused here. Where every capture on one
/// of the row units stays excused so, the restore may have read that unit, and
/// it retires nothing. Where each of the row units has a capture that loses
/// its excuse, the entry is lost whichever the restore read. The captures that
/// are asked are `held`, those that the judged order holds the activation to. One
/// that an eviction ended ahead of the restore is among them, since that restore
/// put the entry back, and one that an eviction ended behind it is not.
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
/// Five limits keep an excuse that a read behind the damage makes false. A
/// read that began again behind the damage on a lease that a refused read
/// returned retires nothing. Where one cut captured the entry on two payload
/// units, its captures are not judged together against a delivery, though it
/// read one of the two whole: one cut names two only if the entry moved. A
/// delivery whose lookup comes after no restore of its tenure retires nothing
/// where no capture says where the tenure's own copy stands, also in a tenure
/// that never published the label, whose answer the restored copy alone can have
/// supplied. Nor does one whose tenure had evicted the entry ahead of the lookup,
/// where a capture says that the own copy stood on another unit: that copy was
/// gone, and it still counts as one that can have answered. And a lookup of the
/// recovery's own evidence can order two rows by its clock sample, which nothing
/// holds to the samples of the live rows, so it can put an answer ahead of the
/// restore that supplied it. The [definition](super::retention_definition) judges
/// no delivery, so no comparison with it shows the last four.
///
/// Evidence from after the activation, in a later tenure, judges only later
/// activations.
pub(super) fn damages(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    damage: &Row,
    bounded: &[&Row],
    (entry, held): (&Row, &[&Row]),
) -> bool {
    let Some(((row_unit, payload), unit)) = entry.captured_units.zip(damage.damaged_unit) else {
        return false;
    };
    if unit != row_unit && unit != payload {
        return false;
    }
    let of_entry = |row: &Row| row.key() == entry.key() && row.label == entry.label;
    let restored =
        |row: &Row| row.kind == ActionKind::Restore && row.records_event() && of_entry(row);
    let began = |row: &Row| Some(Ordinal(row.interval().0));
    let in_tenure = |row: &Row| log.tag(row) == activation.tenure;
    // Whether the tenure restored the entry.
    let held_here =
        (rows.iter()).any(|row| restored(row) && row.cut == activation.cut && in_tenure(row));
    // Whether the load can have met `row`, or a delivery behind the entry's restore where the unit `serves` it.
    let met = |row: &Row, serves: bool| (held_here && serves) || began(row) < Some(activation.at);
    if !met(damage, unit == payload) {
        return false;
    }
    // The activation of the tenure that `restore` belongs to, and the captures that `restore` can have read: those of
    // its entry by the cut of that activation, ahead of it.
    let opened = |restore: &Row| {
        let of_restore = |opened: &&Activation| opened.tenure == log.tag(restore);
        log.activations().iter().find(of_restore)
    };
    let read_by = |restore: &Row| -> Vec<&Row> {
        let opened = opened(restore);
        let captured = opened.and_then(|opened| Some(captured_in(rows, opened, opened.cut?)));
        let of_restore = |row: &&Row| row.key() == restore.key() && row.label == restore.label;
        captured.into_iter().flatten().filter(of_restore).collect()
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
    let row_unit_of = |capture: &Row| capture.captured_units.map(|(row_unit, _)| row_unit);
    // Whether `restore` counts for the activation and began behind `row`.
    let behind = |restore: &Row, row: &Row| {
        restore.cut == activation.cut
            && began(restore) > row.responded
            && (restore.responded < Some(activation.at) || in_tenure(restore))
    };
    // Whether a restore of whatever entry shows that its load read the row unit that `row` names whole behind it, on
    // `row`'s device. A capture of another device says nothing of where the entry stands on this one.
    let unit_read = |row: &Row| {
        let scope = row.evidence.scope();
        let restores = rows.iter().filter(|of| of.kind == ActionKind::Restore);
        let mut behind = restores.filter(|of| of.records_event() && behind(of, row));
        behind.any(|restore| {
            let mut read = read_by(restore);
            read.retain(|of| of.evidence.scope() == scope);
            let met = |of: &Activation| began(row) < Some(of.at) && scope_of(rows, of) == scope;
            opened(restore).is_some_and(met)
                && !read.is_empty()
                && read.iter().all(|of| row_unit_of(of) == row.damaged_unit)
        })
    };
    // Whether a damage row still excuses `capture` if `restore` read the capture's row unit.
    let stays = |capture: &Row, restore: &Row| {
        let (row_unit, payload) = capture.captured_units.unzip();
        bounded.iter().any(|row| {
            let (on_row, on_payload) = (row.damaged_unit == row_unit, row.damaged_unit == payload);
            (row.damaged_unit.is_none() || ((on_row || on_payload) && met(row, on_payload)))
                && row.responded > capture.responded
                && !(on_row && (behind(restore, row) || unit_read(row)))
                && !(on_payload && payload_read(row))
        })
    };
    let row_read = || {
        let judged = held.iter().filter(|row| of_entry(row));
        rows.iter().any(|row| {
            let read = || read_by(row).into_iter().map(row_unit_of);
            let unexcused = |of: Option<u32>| {
                let mut on_it = judged.clone().filter(|capture| row_unit_of(capture) == of);
                on_it.any(|capture| !stays(capture, row))
            };
            restored(row)
                && behind(row, damage)
                && read().any(|of| of == Some(unit))
                && read().all(unexcused)
        })
    };
    !((unit == row_unit && (row_read() || unit_read(damage)))
        || (unit == payload && payload_read(damage)))
}

/// Whether recorded damage accounts for the loss of captured `entry` where
/// `activation`'s load refused the whole cut: a damage row names the unit of
/// one of its [`refusals`], and both stand in the scope of the activation's row. The
/// damage row begins
/// ahead of the activation, as the load has to have met the damage, and ends
/// behind the entry's capture, ahead of each of the [`refusals`], whatever their scope,
/// and ahead of the
/// tenure's first answered lookup. No bound on the damage row's tenure is asked
/// for: a row that a later tenure tags stands behind that tenure's activation,
/// so behind each of those refusals.
pub(super) fn refused_on_damage(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    entry: &Row,
) -> bool {
    let refused = refusals(rows, log, activation);
    let ends = refused.iter().filter_map(|row| row.responded);
    let end = ends.chain(first_lookup(rows, log, activation)).min();
    let device = scope_of(rows, activation);
    rows.iter().any(|row| {
        row.kind == ActionKind::Damaged
            && row.records_event()
            && row.evidence.scope() == device
            && row.interval().0 < activation.at.0
            && (entry.responded < row.responded && row.responded < end)
            && row.damaged_unit.is_some()
            && refused
                .iter()
                .any(|of| of.damaged_unit == row.damaged_unit && of.evidence.scope() == device)
    })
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

/// The `LoadRefused` rows of `activation`'s tenure and cut in the activation's span, of whatever scope, each
/// naming a unit that
/// the load read, and none once the tenure made use of the cut ([`uses_cut`]).
fn refusals<'r>(rows: &[&'r Row], log: &ActivationLog, activation: &Activation) -> Vec<&'r Row> {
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
    drops: &[(Activation, Ordinal)],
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
    pub(super) static DROP_QUALIFICATIONS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The number of entries `activation`'s cut captured before it, where the activation's own tenure dropped that cut ([`dropped_by`]): the entries the drop gave up at the activation, none of which the tenure has to restore. 0 for an activation that names no cut and for one whose tenure did not drop its cut.
/// The count is of the captured entries, each of which names its label. An entry counts once, by its key and label, however many capture rows of the cut name it, and two labels of one key count as two. An entry counts whether or not an effect below the activated tenure had removed it from the set the tenure would have had to restore. A capture of the cut recorded behind the activation does not count, though the rule on a later hit reads the dropped cut's entries up to the drop.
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

/// What one key's orders keep, or its failure, or the reason of a judgment that gives
/// neither.
type Judged = Result<Result<Kept, Failure>, Inconclusive>;

/// What the orders of each key say that a rule of a retained set reaches.
pub(super) struct Joined {
    /// Each activation whose own tenure dropped its cut, with the drop's ordinal.
    drops: Vec<(Activation, Ordinal)>,
    keys: Vec<(KeyId, Judged)>,
}

impl Joined {
    /// Searches the orders of each key of `rows`, which stand in the order of their
    /// response ordinals, each search in the steps of `budget`. `counted` holds the fact
    /// rows that the recovery ledger counts. With `account`, each claim's membership is
    /// read from every order of its key.
    pub(super) fn of(
        rows: &[&Row],
        counted: &[&Row],
        log: &ActivationLog,
        budget: &mut SearchBudget,
        account: bool,
    ) -> Self {
        let drops = drops(rows, log);
        let keys = each_key(rows, counted, log, &drops, None, |orders| {
            orders.judge(budget, account)
        });
        Self { drops, keys }
    }

    /// Whether an order that breaks no rule bears `key` out. It is a legal order of
    /// the key's operations as well, so the key search has one. Where two readings of a
    /// sample part, one of them has such an order, and the sample stays the reason.
    pub(super) fn bears_out(&self, key: KeyId) -> bool {
        let stands = |judged: &Judged| {
            matches!(judged, Ok(Ok(_)) | Err(Inconclusive::UnplacedSample { .. }))
        };
        (self.keys.iter()).any(|(of, judged)| *of == key && stands(judged))
    }

    /// What each retained set holds of its cut, for every key that stands: each captured
    /// entry that an activation names the cut of, with whether the orders of its key all
    /// keep it in the set and whether some do. An entry that none keeps is an exclusion:
    /// an eviction, an expiry or a visibility end, an acknowledged invalidation or a
    /// replacement took it out, or its landing is live-only.
    pub(super) fn retained_set(&self) -> impl Iterator<Item = &Member> {
        let kept = self.keys.iter().filter_map(|(_, judged)| match judged {
            Ok(Ok(kept)) => Some(&kept.claims),
            _ => None,
        });
        kept.flatten()
    }
}

/// Judges the start of each tenure and each retained set, whose orders `joined`
/// holds.
pub(super) fn judge_retention(
    rows: &[&Row],
    log: &ActivationLog,
    joined: &Joined,
    activations: &mut Activations,
) -> Result<Option<Inconclusive>, Violation> {
    let started = judge_starts(rows, log, &joined.drops);
    let mut bound = None;
    let mut failed = None;
    for (_, judged) in &joined.keys {
        match judged {
            Ok(Ok(kept)) => {
                for _ in 0..kept.members {
                    activations.activate(Obligation::Restart);
                }
            }
            Ok(Err(failure)) => failed = failed.or(Some(*failure)),
            Err(reason) => bound = Inconclusive::foremost(bound, Some(*reason)),
        }
    }
    // Of a failed start and a failed key, the one whose row stands first.
    match (started, failed) {
        (Err((start, violation)), Some((at, _))) if start <= at => Err(violation),
        (_, Some((_, violation))) | (Err((_, violation)), None) => Err(violation),
        (Ok(()), None) => Ok(bound),
    }
}

fn drops(rows: &[&Row], log: &ActivationLog) -> Vec<(Activation, Ordinal)> {
    (log.activations().iter())
        .filter_map(|activation| Some((*activation, dropped_by(rows, log, activation)?)))
        .collect()
}

/// Each claim's membership in the orders of `entry`'s key in which no effect of unknown
/// outcome that `settled` picks covers the entry. Such an effect may still have landed for
/// another version of the key. A search of these orders that stops at its bound gives no
/// claim. An order that loses an entry counts here as well, so no fact is asked for.
pub(super) fn sparing(
    rows: &[&Row],
    log: &ActivationLog,
    entry: &Row,
    settled: &dyn Fn(&Row) -> bool,
) -> Vec<Member> {
    let drops = drops(rows, log);
    let keys = each_key(rows, &[], log, &drops, entry.key(), |orders| {
        orders.sparing(entry.label, settled)
    });
    Joined { drops, keys }.retained_set().copied().collect()
}

/// Judges the cut that each activation names, or the cold start where it names
/// none. A failure stands at its activation where the tenure's own rows cannot
/// excuse it, and at the tenure's end otherwise.
fn judge_starts(
    rows: &[&Row],
    log: &ActivationLog,
    drops: &[(Activation, Ordinal)],
) -> Result<(), Failure> {
    for (index, activation) in log.activations().iter().enumerate() {
        let Some(op) = activation.op else {
            continue;
        };
        if let Some(cut) = activation.cut {
            let retired = (drops.iter())
                .any(|(dropper, _)| dropper.at < activation.at && dropper.cut == Some(cut));
            if retired {
                let rule = rule!("host loss activated a cut no capture recorded");
                return Err((activation.at, fail(op, rule)));
            }
            let recorded = !captured_in(rows, activation, cut).is_empty()
                || recorded_before(rows, activation, cut);
            if recorded {
                continue;
            }
        }
        let next = log.activations().get(index + 1);
        let end = next.map_or(Ordinal(u32::MAX), |next| next.at);
        judge_cold_start(rows, log, activation, op, drops).map_err(|failure| (end, failure))?;
    }
    Ok(())
}

/// What `judge` says of the orders of each key that a rule of a retained set
/// reaches: one with a capture of a label of its own, and each key where a cut
/// started a tenure, which can use the entry of a live-only landing.
fn each_key(
    rows: &[&Row],
    counted: &[&Row],
    log: &ActivationLog,
    drops: &[(Activation, Ordinal)],
    of: Option<KeyId>,
    mut judge: impl FnMut(&mut Orders<'_, '_>) -> Judged,
) -> Vec<(KeyId, Judged)> {
    let live: Vec<&Row> = (rows.iter().copied())
        .filter(|row| !row.evidence.is_recovery())
        .collect();
    // Where an effect can have read its sample. A tenure refuses it where a row behind the
    // effect read an earlier second there, and where one published ahead of a deadline
    // that the sample had reached. An end that reads a sample from behind a later
    // activation stands behind that activation too, so there the sample stays open.
    let placed = |effect: &Row, end: &Row| {
        let (began, ended) = effect.interval();
        let sample = effect.sample();
        let over = |tenure: Tenure| {
            let mut later = log.activations().iter().filter(|of| of.tenure > tenure);
            later.any(|of| of.at.0 < began)
        };
        let lapsed = |row: &Row, tenure: Tenure| {
            matches!(row.kind, ActionKind::Publish | ActionKind::Replace)
                && row.outcome == Some(Outcome::Acknowledged)
                && log.clock_domain(row) == Some(tenure)
                && row.interval().0 > ended
                && expired(row.deadline, effect.clock)
        };
        let places = placements(&live, effect, log.place(effect), log.latest(effect), log);
        let fits = places.iter().filter(|place| {
            place.floor <= sample
                && place
                    .ceiling
                    .is_none_or(|later| sample <= Some(later.sample))
                && !live.iter().any(|row| lapsed(row, place.tenure))
        });
        fits.fold((false, false), |(inside, outside), place| {
            let here = Some(place.tenure) == log.clock_domain(end);
            (inside || here, outside || !here || over(place.tenure))
        })
    };
    // Whether `effect` keeps a publication behind it from landing, by its deadline: where
    // its sample was read in that tenure alone, or is `taken` to have been.
    let bars = |effect: &Row, row: &Row, taken: bool| {
        let publishes = matches!(row.kind, ActionKind::Publish | ActionKind::Replace);
        publishes
            && effect.interval().1 < row.interval().0
            && expired(row.deadline, effect.clock)
            && {
                let (here, elsewhere) = placed(effect, row);
                here && (taken || !elsewhere)
            }
    };
    // Whether an end can have read an effect's sample, and whether it need not have. An
    // effect that began ahead of the end's answer can stand ahead of the end, and the order
    // says whether it does ([`Orders::date`]). The key's own rows are operations of the
    // order, whose clock has their seconds.
    let reads = |effect: &Row, end: &Row| {
        if effect.key() == end.key() || effect.interval().0 > end.interval().1 {
            return (false, false);
        }
        match log.clock_domain(effect) {
            None => placed(effect, end),
            tenure => (tenure == log.clock_domain(end), false),
        }
    };
    let derived = Derived::of(&live, log);
    // An activation takes effect at its answer, whenever its request went out.
    let restarts = rows.iter().filter(|row| row.kind == ActionKind::Restart);
    let restarts = restarts.map(|&row| {
        let mut answered = row.clone();
        answered.invoked = None;
        answered
    });
    let restarts: Vec<Row> = restarts.collect();
    let claims = claims(rows, counted, &live, log, drops);
    let drops = drops.iter().filter_map(|&(activation, at)| {
        Some(Dropped {
            tenure: activation.tenure,
            cut: activation.cut?,
            at,
        })
    });
    let drops: Vec<Dropped> = drops.collect();
    let recovered = log.activations().iter().any(|of| of.cut.is_some());
    let mut keys = Vec::new();
    for key in searched_keys(rows) {
        if of.is_some_and(|of| of != key) {
            continue;
        }
        let captured = rows.iter().any(|row| {
            row.kind == ActionKind::Captured && row.records_event() && row.key() == Some(key)
        });
        if recovered || captured {
            // An end can rest on a sample that two tenures could hold. The key is then judged
            // without that sample and with it, since each reading can admit a landing that
            // the other refuses. Where the two part, the sample is the reason.
            let ops = key_ops(&live, &derived, key);
            let mut judge = |taken: bool| {
                let read = (&*live, rows, &*restarts);
                let mut orders = orders(read, log, key, &ops, &claims, &drops);
                orders.date(&live, &|effect, end| {
                    let (here, elsewhere) = reads(effect, end);
                    here && (taken || !elsewhere)
                });
                orders.refuse(&|row| live.iter().any(|effect| bars(effect, row, taken)));
                judge(&mut orders)
            };
            let unplaced = |end: &&Row| {
                let mut sampled = live.iter().filter(|effect| effect.sample().is_some());
                sampled.any(|effect| reads(effect, end) == (true, true))
            };
            let unplaced = ops.iter().filter(|row| row.ends_by_expiry()).any(unplaced);
            let judged = judge(false).and_then(|without| {
                if !unplaced {
                    return Ok(without);
                }
                match (without, judge(true)?) {
                    (Ok(_), Err((_, failed))) | (Err((_, failed)), Ok(_)) => {
                        Err(Inconclusive::UnplacedSample { op: failed.op })
                    }
                    (Ok(without), Ok(with)) => Ok(Ok(with.beside(&without))),
                    (_, with) => Ok(with),
                }
            });
            keys.push((key, judged));
        }
    }
    keys
}

/// The captured entries that each activation is judged on: those that its cut
/// captured ahead of it, and none where its own tenure dropped the cut.
fn claims<'r>(
    rows: &[&'r Row],
    counted: &[&Row],
    live: &[&Row],
    log: &ActivationLog,
    drops: &[(Activation, Ordinal)],
) -> Vec<Claim<'r>> {
    let mut claims = Vec::new();
    for (index, activation) in log.activations().iter().enumerate() {
        let dropped = drops.iter().any(|(dropper, _)| dropper.at == activation.at);
        let Some(cut) = activation.cut.filter(|_| !dropped) else {
            continue;
        };
        let captured = captured_in(rows, activation, cut);
        for &entry in &captured {
            let in_tenure = |row: &Row| {
                row.records_event()
                    && log.tag(row) == activation.tenure
                    && row.acquired_key() == entry.key()
                    && row.label == entry.label
            };
            let restored = rows.iter().any(|row| {
                row.kind == ActionKind::Restore && row.cut == Some(cut) && in_tenure(row)
            });
            // A removal accounts for an entry that the tenure left out. A live lookup that
            // found the entry, or an end of it, shows that the tenure held it. A miss shows
            // nothing, also where it names the entry's label.
            let held = live.iter().any(|row| {
                let shows = match row.kind {
                    ActionKind::Lookup => {
                        matches!(row.outcome, Some(Outcome::Hit | Outcome::Expired))
                    }
                    ActionKind::Evict | ActionKind::Expire | ActionKind::VisibilityEnded => true,
                    _ => false,
                };
                shows && in_tenure(row)
            });
            claims.push(Claim {
                activation: index,
                entry,
                restored,
                excused: (!held && removed(rows, counted, live, log, activation, entry))
                    || excused(rows, log, activation, entry, &captured),
            });
        }
    }
    claims
}

/// Whether damage accounts for the loss of `entry` where `activation` is held to the
/// captures `held` of its cut. Fewer captures witness for fewer reads, so what is
/// excused beside some captures is excused beside a part of them.
pub(super) fn excused(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    entry: &Row,
    held: &[&Row],
) -> bool {
    refused_on_damage(rows, log, activation, entry)
        || damaged_before_serving(rows, log, activation, entry.responded, |row, all| {
            row.damaged_unit.is_none() || damages(rows, log, activation, row, all, (entry, held))
        })
}

/// After a capture, `judge_cold_start` rejects an activation that names no cut or names a cut with neither a matching capture nor a prior cut record. Whole-volume damage recorded at or below `activation`'s tenure, after the latest capture before `activation` and before the first lookup `activation`'s tenure answers, admits either case. For `activation.cut == None`, [`behind_drop`] can also admit the cold start.
fn judge_cold_start(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    op: OpId,
    drops: &[(Activation, Ordinal)],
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
