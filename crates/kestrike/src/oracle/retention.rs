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
//!   it, below that tenure or in it where the tenure does not restore the entry. A
//!   visibility end of an entry that an earlier row took out reports that removal
//!   and makes none.
//! - Each capture row of the cut is a member of its own. An end behind one takes
//!   nothing from a later one, and a cover takes the entry out for each.
//! - A capture is bound to the landing at its place, and an acknowledgment behind it
//!   is no origin of it. Where a capture stands ahead of every landing of its label,
//!   no order explains the entry. It is a member as well, since the cut holds it, and
//!   no effect takes it out.
//! - The tenure restores each member from the cut, unless recorded damage accounts
//!   for its loss ([`damages`]). A member that the tenure evicts ahead of its first
//!   restore from the cut is a stale refusal standing in for a recorded eviction.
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
//! later second rests on a sample that two tenures could hold, the key is judged once for
//! each way to give every such sample a tenure, as if the rows recorded it. In none of them
//! does a clock go back. The key passes or fails where every reading does, and it fails where
//! one loses an entry under a publication that no order of any reading lands without a loss.
//! Where the readings part otherwise the sample is the reason. Where there are more than 64
//! ways, the key is read once, with each sample read wherever an end asks for it and keeping
//! no attempt from landing. Every order that some place of the samples allows is one there, so
//! a key with none fails. So does one that loses an entry there under a publication that no
//! such order lands without a loss, and any other has no verdict. In
//! `(1C3?~@10 T<0 A1<5 C2?~@6 nxA )1 B4?<9 1<B T<1 rB`, in the
//! [notation](super::retention_notation), the end needs second 6 in the later tenure, and B
//! can only land there if second 10 was read in the earlier one.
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
//! Three limits stand. The first lets a loss or a wrong use pass. A
//! sample that no row places, and that the clocks leave to one tenure alone, sets no floor for
//! the clock of a capture, a restore or a use that is requested behind it.
//! So `m@11 T A1<5 (1dA@9 C3?~@10 0<A )1 T<0` and
//! `m@11 A1<20 0<A T<0 rA (1dA@9 C3?~@10 rA )1 T<0` pass, where the capture and the second
//! restore stand at second 10 or later and so behind the expiry, and
//! `m@11 A1 0<A T<0 eA (1hA C3?~@9 rA )1` passes, where the hit at second 1 stands ahead of the
//! restore and finds an evicted entry.
//!
//! The second is that a key with no such end is judged without the samples that two tenures
//! could hold, since each alone can have been read elsewhere. Two of them need not have been,
//! where no one clock holds both, as second 8 and behind its answer second 6. So
//! `B1w 0<B (1C3?~@10 T<0 )1 C2?~@6 A2<5` passes wrongly, and
//! `B1w 0<B A5w?<9 T<0 C2?~@8 C3?~@6 A4?<5 1<A T<1` fails wrongly, where either sample keeps
//! the second attempt from landing.
//! No recorder of the tree writes a sample that no row places, since each files an upload as
//! its owner's.
//!
//! The third goes both ways. Each such sample is asked alone whether another tenure can
//! have held it. Where no one clock holds two of them, as second 8 and behind its answer
//! second 6, each tenure read one, and the check does not see it. In
//! `B1w 0<B T<0 A5w?<9 C2?~@8 C3?~@6 A4?<5 1<A T<1` either one keeps the second attempt from
//! landing. The check lets it land, and so it fails the omission of A, which is live-only. With
//! `rA` behind, it passes that restore, which should fail.
//!
//! # Where the rows fit two runs
//!
//! The same rows can be those of a right run and of a wrong one. Then neither word is the
//! check's to say. A key that passes is read again in each of five ways that its rows allow
//! as well ([`Doubt`]), and where it fails in one it has no verdict. A failure stands
//! whatever another reading says.
//!
//! - An attempt of unknown outcome lands though an entry of its own label had: a removal that
//!   no row records freed the label. In `A1? hA A2? 0<A x1 T<0` the hit shows that the first
//!   attempt landed. It does not show that the same copy was there at the capture. The cut
//!   can hold the first landing, which the invalidation covers, or a second one, which the
//!   tenure lost. An acknowledged publication of the label refuses every other attempt of it.
//!   And an attempt behind the capture, or one that the clock of its fill's own tenure bars,
//!   is in no cut, so the omission in `A3? 0<A x3 A5? T<0` is right in both runs, and the key
//!   passes.
//! - A visibility end behind an earlier end in its tenure that a restore undid tells of that
//!   earlier one. In `A1 0<A T<0 rA eA rA 1<A ngA T<1` the end of the grace can be that of the
//!   evicted copy. Then nothing took the restored one out of the cut, and the tenure lost it.
//! - An eviction, an expiry or a visibility end that was open across an activation took hold
//!   behind it, and the entry was owed there. In `A3 (1eA 0<A T<0 )1` the eviction can stand on
//!   either side of the takeover. This reading asks for a loss alone.
//! - An end by expiry read no sample of the other key that was still open at its answer, and
//!   none that no row places. In `A1<5 0<A (1C3@9 nxA )1 T<0` the end read second 9 from the
//!   same clock, or came a moment ahead of its deadline. A sample of the end's tenure that is
//!   answered ahead of the end's own answer bears the second out.
//! - A restore that can have read a damaged row unit or another one read the damaged one,
//!   whole. Then each capture that the cut held answers for its unit, one that an end took
//!   out among them. Only damage of its own units excuses a sibling, and a capture that bears
//!   one number was read by the restore. The sample of a recovered lookup orders a delivery
//!   against the damage there.
//!
//! A binding of a captured entry makes it a member, and a load that leaves it out fails. So
//! where a history holds one, the cut counts as holding its entry whichever attempt of the
//! label gave it, also one behind the capture ([`Doubt::Bound`]), and a loss there is a loss:
//! `A1? 0<A x1 A2? bA T<0` fails where `A1? 0<A x1 A2? T<0` passes.
//!
//! Nor does a cover excuse an omission that was sent behind an answer of the activated tenure on
//! the key: the tenure had answered without the entry. What excuses it has to be able to lie
//! ahead of that answer ([`Doubt::Replied`]), so `A1? 0<A T<0 m x1 A2?` fails. This is asked
//! where the label has a second attempt. With one alone the older rule stands, by which the load
//! can have been at work still and the cover made the restore needless. So `A1 0<A T<0 m x1`
//! passes, and a loss can hide there.
//!
//! An entry that only effects of unknown outcome took out is an unknown exclusion of the
//! account, also where another row proves that such an effect landed
//! ([`preserved`](super::preservation::preserved)).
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
//! The captures of one cut stand under one scope of evidence. The check counts each of them
//! whatever scope it bears, so a load owes what two hypotheses say of its cut, and one that
//! is right under either of them can fail wrongly. No recorder of the tree writes two.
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
//! After a capture, `judge_cold_start` rejects an activation that names no cut or names a cut with neither a matching capture nor a prior cut record, even when every later lookup misses. Whole-volume damage recorded at or below the activation's tenure, after the latest capture before the activation and before the first lookup the activation's tenure answers, admits either case. For an activation that names no cut, [`behind_drop`] can also admit the cold start.
//!
//! A damage row naming one of an entry's units stops
//! excusing the entry once a read behind the row must have read that unit
//! whole. A restore of the entry reads the row unit. Where a capture bears one number for
//! both units, the entry can be a fill that the load replays from the journal, and the number
//! its payload unit's: a restore of it read the journal's record then. It can be a checkpoint's
//! as well. No row says which, so a restore retires no damage of that unit, and a history that
//! rests on it has no verdict. A restore counts where it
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
//! Of two row units or more the restore read one, so the captures that the
//! judged order holds the activation to are judged together: it retires nothing
//! where it may have read one whose captures all stay excused. Of two payload
//! units a delivery retires nothing.
//!
//! No damage excuses a loss behind a lookup that the activated tenure replied to, since the
//! tenure had replied without it. The lookup counts where its reply came ahead of the
//! damage's record, and by its place: one
//! whose answer came behind the damage stands ahead of it where an operation of its tenure
//! between the two says so.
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
//! the device unit of one journal block that the load read. It excuses no entry by itself: a damage row that names
//! the unit does, behind the entry's capture, behind no lookup that the tenure answered, ahead of the activation's
//! first refusal row, with which the load had ended, and at or below the tenure. It excuses each member of that
//! activation's retained set while the tenure made no use of the cut, and a refusal row counts between its activation
//! and the next one alone ([`refusals`]).
//! No restore retires a damage row here: the row's writer names a block only for damage recorded behind the cut's
//! record and the last restore from the cut. The rows do not tell which block failed the load's checks, so the pair
//! accounts for the refusal and proves no cause. The members stay in the retained set and the cut stays
//! live, so a later activation of the cut owes its restores. A refusal with no damage row on its unit excuses nothing,
//! and damage on a unit that no refusal names excuses only the entries on that unit.

use super::action::ActionKind;
use super::bounds::SearchBudget;
use super::candidates::{Derived, key_ops, placements, searched_keys};
use super::history::History;
use super::ids::{CutId, KeyId, OpId, Ordinal, Tenure};
use super::key_model::expired;
use super::obligation::Obligation;
use super::outcome::{LoadCause, Outcome};
use super::retention_order::{
    Claim, Doubt, Dropped, Failure, Kept, Member, Orders, orders, sent_behind_a_reply,
};
use super::row::Row;
use super::tenure::{Activation, ActivationLog, Place};
use super::verdict::{Activations, Inconclusive, RuleText, Violation};

const LOST: &str = "a retained entry outside every damage set was lost on host loss";
const STALE: &str = "a recovery-time stale refusal stood in for a recorded eviction";

const fn fail(op: OpId, rule: RuleText) -> Violation {
    Violation {
        obligation: Obligation::Restart,
        op,
        rule,
    }
}

/// Whether every legal order places `first` before `last` when both take
/// effect in `segment`: real time or the segment's clock orders them
/// directly, or orders each around one operation of that clock domain. No check
/// holds the clock sample of a recovered lookup to those of the live rows, so it
/// orders nothing.
pub(super) fn precedes(
    rows: &[&Row],
    first: &Row,
    last: &Row,
    segment: Tenure,
    log: &ActivationLog,
) -> bool {
    ordered(rows, (first, last), segment, log, false)
}

/// What [`precedes`] says, with the samples of recovered lookups counted where `recovered`.
fn ordered(
    rows: &[&Row],
    (first, last): (&Row, &Row),
    segment: Tenure,
    log: &ActivationLog,
    recovered: bool,
) -> bool {
    let by_time = |a: &Row, b: &Row| a.interval().1 < b.interval().0;
    let counts = |row: &Row| recovered || !row.evidence.is_recovery();
    let sample = |row: &Row| row.sample().filter(|_| counts(row));
    let by_clock = |a: &Row, b: &Row| sample(a).zip(sample(b)).is_some_and(|(a, b)| a < b);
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

/// Tells the lookups that `activation`'s tenure answered.
fn answered_by(log: &ActivationLog, activation: &Activation) -> impl Fn(&Row) -> bool {
    |row| {
        row.kind == ActionKind::Lookup
            && row.outcome.is_some_and(Outcome::is_answer)
            && log.tag(row) == activation.tenure
    }
}

/// Whether a lookup that `replied` accepts was answered ahead of the record of `damage`, or
/// comes before that record in its tenure's order ([`precedes`]), as where it read an earlier
/// second than a row that had ended by then. The damage explains nothing of what
/// that lookup answered, also where the answer came behind it.
fn follows_a_reply(
    rows: &[&Row],
    log: &ActivationLog,
    damage: &Row,
    replied: &dyn Fn(&Row) -> bool,
) -> bool {
    let mut record = damage.clone();
    record.invoked = None;
    let mut lookups = rows.iter().filter(|row| replied(row));
    lookups.any(|lookup| precedes(rows, lookup, &record, log.tag(lookup), log))
}

/// Whether a damage row that `names` accepts was recorded after `captured`, at
/// or below `activation`'s tenure, and behind no lookup that `replied` accepts
/// ([`follows_a_reply`]). Retention passes each lookup that its tenure answered,
/// and preservation those of the member's own key, or of any key where that one was never
/// looked up. `names` reads each such row
/// beside every one within the upper bounds, also those ahead of `captured`.
pub(super) fn damaged_before(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    captured: Option<Ordinal>,
    replied: &dyn Fn(&Row) -> bool,
    names: impl Fn(&Row, &[&Row]) -> bool,
) -> bool {
    let bounded = rows.iter().copied().filter(|row| {
        row.kind == ActionKind::Damaged
            && row.records_event()
            && log.tag(row) <= activation.tenure
            && !follows_a_reply(rows, log, row, replied)
    });
    let bounded: Vec<&Row> = bounded.collect();
    let mut behind = bounded.iter().filter(|row| row.responded > captured);
    behind.any(|row| names(row, &bounded))
}

/// Whether `damage` accounts for the loss of `entry` when `activation` is
/// judged. It does where a row of `refused`, the activation's [`refusals`],
/// names its unit, and it stands ahead of each of them and behind no lookup that
/// the tenure answered, whatever units the entry holds. It
/// does as well where it names the entry's row
/// unit or payload unit and nothing retired it. A read behind the damage row
/// that must have read the named unit whole retires it:
///
/// - for the row unit, a restore of the entry from the activation's cut
///   that began after the row and answered before the activation, or that
///   began after the row in its tenure, and whose captures name the unit,
///   alone or beside others judged with it;
/// - for the payload unit, a complete delivery of the entry's label that
///   responded before the activation and whose lookup comes after the row,
///   where each copy that can have supplied the answer stands on the unit.
///
/// A capture that bears one number twice is taken to name its payload unit alone. It can be
/// that of a fill that the load replays from the journal, and the capture names no unit of the
/// fill's record there. Then a restore of it read the record, and a delivery alone reads
/// the unit: no restore retires damage of it, whatever another capture bears. Nor does a
/// restore that read the record alone retire damage of a row unit with the same number. It can
/// be a checkpoint's row as well, and `surely` asks for that one.
///
/// Captures on more than one row unit leave open which of them the restore
/// read, so they are judged together, against `bounded`, the damage rows that
/// can excuse a loss at the activation. Were a row unit the one that the
/// restore read, a capture on that unit would stay excused only by a row
/// behind the capture that names the row unit behind the restore's start, or
/// the payload unit with no delivery to retire it, or the unit that a refusal
/// names, or the whole volume, which the
/// account of preservation leaves out of `bounded`. Where every capture on one
/// of the row units stays excused so, the restore may have read that unit, and
/// it retires nothing. Where each of the row units has a capture that loses
/// its excuse, the entry is lost whichever the restore read. The captures that
/// are asked are `held`, those that the judged order holds the activation to. One
/// that an eviction ended ahead of the restore is among them, since that restore
/// put the entry back. One that an eviction ended behind it is not, nor one that a
/// cover took out: nothing is owed for either, so neither says what the restore read.
///
/// Two copies can have supplied an answer. The restored copy can have unless
/// the lookup comes before each restore of the entry in its tenure; the
/// restore's captures say where it stands. The tenure's own copy can have
/// unless the lookup comes after such a restore, or after an end of the entry
/// there; the tenure's captures of the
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
/// Six limits keep an excuse that a read behind the damage makes false. A
/// restore of another entry that the same row unit holds retires nothing. A
/// read that began again behind the damage on a lease that a refused read
/// returned retires nothing. Where one cut captured the entry on two payload
/// units, its captures are not judged together against a delivery, though it
/// read one of the two whole: one cut names two only if the entry moved. A
/// delivery whose lookup comes after no restore of its tenure retires nothing
/// where no capture says where the tenure's own copy stands, also in a tenure
/// that never published the label, whose answer the restored copy alone can have
/// supplied; the [definition](super::retention_definition) judges no delivery,
/// so no comparison with it shows this one. And what a lookup found does not place
/// it. In `A1 0<A T<0 (1m B2 qA )1`, in the
/// [notation](super::retention_notation), the miss is open beside a publication that
/// was answered ahead of the damage and that nothing took away. So it looked ahead
/// of both and had shown the loss, and the damage excuses it. The same holds of a hit that
/// has to stand ahead of an end of its entry, as in `A1 0<A T<0 B2 (1hB eB qA )1`. The
/// definition excuses both as well. Nor does the restore that a hit needs place it. In
/// `A1 0<A T<0 rA ngA (1hA uA rA )1 T<0`, with the whole entry delivered, the end took A
/// out, so the hit stands behind the second restore and with it behind the damage. The
/// lookup only overlaps the two, so its delivery retires nothing.
///
/// A seventh limit is a recorder's. One that writes the lookup of a GET where the
/// GET ends, as the takeover histories do, dates a read that began ahead of the
/// damage behind it. That read then retires an excuse that stands, and a right
/// recovery can fail. A read that began behind the damage, with its lookup ahead of it,
/// retires nothing.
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
    (entry, held, surely): (&Row, &[&Row], bool),
) -> bool {
    let Some(((row_unit, payload), unit)) = entry.captured_units.zip(damage.damaged_unit) else {
        return false;
    };
    // Whether `row` is damage of the unit that a refusal names, which excuses each member.
    let of_refusal = |row: &Row| {
        row.damaged_unit.is_some()
            && (refused.iter()).any(|refusal| refusal.damaged_unit == row.damaged_unit)
            && (refused.iter()).all(|refusal| row.responded < refusal.responded)
            && !follows_a_reply(rows, log, row, &answered_by(log, activation))
    };
    if of_refusal(damage) {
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
    let before =
        |first: &Row, lookup: &Row| ordered(rows, (first, lookup), log.tag(lookup), log, surely);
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
    // tenure's own copy unless a restore or an end of the entry comes before the lookup, and the restored copy unless
    // the lookup comes before each restore. The restores of one tenure name one cut, so any of them says where the
    // restored copy stands.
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
        let gone = |row: &&&Row| {
            let ends = matches!(
                row.kind,
                ActionKind::Evict | ActionKind::Expire | ActionKind::VisibilityEnded
            );
            ends && row.records_event() && of_entry(row) && in_tenure(row)
        };
        let replaced = restores.clone().any(|restore| before(restore, lookup))
            || rows.iter().filter(gone).any(|end| before(end, lookup));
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
    // Whether a damage row still excuses `capture` if `restore` read the capture's row unit. Where the excuse has
    // to stand `surely`, damage of its units alone does, and a fill of one number was read by the restore.
    let stays = |capture: &Row, restore: &Row| {
        let (row_unit, payload) = capture.captured_units.unzip();
        let one_number = row_unit == payload;
        bounded.iter().any(|row| {
            let on_payload = row.damaged_unit == payload && !(surely && one_number);
            let on_row = row.damaged_unit == row_unit && !on_payload;
            row.responded > capture.responded
                && ((!surely && (of_refusal(row) || row.damaged_unit.is_none()))
                    || (on_row && began(restore) < row.responded)
                    || (on_payload && !payload_read(row)))
        })
    };
    let row_unit_of = |capture: &Row| {
        let units = capture.captured_units;
        units.map(|(row_unit, payload)| (row_unit, row_unit == payload))
    };
    let row_read = || {
        let judged = held.iter().filter(|row| of_entry(row));
        rows.iter().any(|row| {
            let read = || read_by(row).into_iter().map(row_unit_of);
            let unexcused = |of| {
                let mut on_it = judged.clone().filter(|capture| row_unit_of(capture) == of);
                on_it.any(|capture| !stays(capture, row))
            };
            restored(row)
                && row.cut == activation.cut
                && began(row) > damage.responded
                && (row.responded < Some(activation.at) || log.tag(row) == activation.tenure)
                && read().any(|of| of.is_some_and(|(at, one)| at == unit && (surely || !one)))
                && read().all(unexcused)
        })
    };
    !(if unit == payload {
        payload_read(damage) || (unit == row_unit && row_read())
    } else {
        row_read()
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

/// The readings of one key's samples, at the most: six samples of either of two tenures.
const MAX_READINGS: usize = 64;

/// `live` with a tenure on record for each sample that no row places, once for each way to do
/// so in which no clock goes back and no tenure published behind a sample that had reached
/// the deadline. `None` for more ways than [`MAX_READINGS`]. The rows of `key` stay as they
/// are, since its orders place them.
fn placings(live: &[&Row], key: KeyId, log: &ActivationLog) -> Option<Vec<Vec<Row>>> {
    let fits = |way: &[Row], at: usize, tenure: Tenure| {
        let (effect, back) = (&way[at], |ahead: &Row, behind: &Row| {
            let samples = ahead.sample().zip(behind.sample());
            ahead.interval().1 < behind.interval().0 && samples.is_some_and(|(a, b)| a > b)
        });
        let lapsed = |row: &Row| {
            matches!(row.kind, ActionKind::Publish | ActionKind::Replace)
                && row.outcome == Some(Outcome::Acknowledged)
                && row.interval().0 > effect.interval().1
                && expired(row.deadline, effect.clock)
        };
        let mut read_there = way
            .iter()
            .filter(|row| log.clock_domain(row) == Some(tenure));
        read_there.all(|row| !back(row, effect) && !back(effect, row) && !lapsed(row))
    };
    let mut ways = vec![live.iter().map(|&row| row.clone()).collect::<Vec<Row>>()];
    for (at, effect) in live.iter().enumerate() {
        let placed = log.clock_domain(effect).is_some();
        if placed || effect.sample().is_none() || effect.key() == Some(key) {
            continue;
        }
        let places = placements(live, effect, log.place(effect), log.latest(effect), log);
        let mut longer = Vec::new();
        for (way, place) in ways
            .iter()
            .flat_map(|way| places.iter().map(move |of| (way, of)))
        {
            let mut way = way.clone();
            way[at].target = Some(Place::In(place.tenure));
            if fits(&way, at, place.tenure) {
                longer.push(way);
            }
        }
        ways = longer;
        if ways.len() > MAX_READINGS {
            return None;
        }
    }
    Some(ways)
}

/// What the readings of one key say together. It passes where each of them has an order that
/// breaks no rule and none of them loses an entry, and it fails where none has such an order.
/// A loss under a publication that no such order of any reading lands is one wherever the
/// samples were read, and fails too. Where the readings part otherwise the sample is the
/// reason.
fn joined(readings: Vec<Result<Kept, Failure>>) -> Judged {
    let failed = readings.iter().filter_map(|reading| reading.as_ref().err());
    let failed = failed.copied().next_back();
    let Some(kept) = readings.into_iter().flatten().reduce(Kept::beside) else {
        return Ok(Err(failed.expect("the empty set")));
    };
    match (kept.loss(), failed) {
        (Some(loss), _) => Ok(Err(loss)),
        (None, Some((_, failed))) => Err(Inconclusive::UnplacedSample { op: failed.op }),
        (None, None) => Ok(Ok(kept)),
    }
}

/// What a key that passes as `kept` keeps beside another reading of its rows. Where it fails
/// there, the rows fit a right run and a wrong one, and the key has no pass. A loss of an entry
/// that a binding makes a member is a loss.
fn doubted(mut kept: Kept, doubt: Doubt, read: Judged) -> Judged {
    match read? {
        Ok(other) => return Ok(Ok(kept.in_doubt(&other))),
        Err(failure) if matches!(doubt, Doubt::Bound | Doubt::Replied) => return Ok(Err(failure)),
        // An end that took hold late can break another rule than by a loss. Then it did not.
        Err((_, Violation { rule, .. }))
            if doubt == Doubt::Late && ![LOST, STALE].contains(&rule.text()) => {}
        Err((_, Violation { op, .. })) => {
            let reason = match doubt {
                Doubt::Beside | Doubt::Wherever => Inconclusive::UnplacedSample { op },
                _ => Inconclusive::UnknownExclusion { op },
            };
            kept.doubt = kept.doubt.or(Some(reason));
        }
    }
    Ok(Ok(kept))
}

/// What the orders of each key say that a rule of a retained set reaches.
pub(super) struct Joined {
    /// Each activation whose own tenure dropped its cut, with the drop's ordinal.
    drops: Vec<(Activation, Ordinal)>,
    keys: Vec<(KeyId, Judged)>,
}

impl Joined {
    /// Searches the orders of each key of `rows`, which stand in the order of their
    /// response ordinals, each search in the steps of `budget`. With `account`, each
    /// claim's membership is read from every order of its key.
    pub(super) fn of(
        rows: &[&Row],
        log: &ActivationLog,
        budget: &mut SearchBudget,
        account: bool,
    ) -> Self {
        let drops = drops(rows, log);
        let keys = each_key(rows, log, &drops, (None, account), |orders| {
            orders.judge(budget, account)
        });
        Self { drops, keys }
    }

    /// Whether an order that breaks no rule bears `key` out. It is a legal order of
    /// the key's operations as well, so the key search has one. Where two readings of a
    /// sample part, one of them has such an order, and the sample stays the reason. So it does
    /// where the key asks for more places than are read, and no order that any of them allows
    /// is missing.
    pub(super) fn bears_out(&self, key: KeyId) -> bool {
        let stands = |judged: &Judged| {
            matches!(
                judged,
                Ok(Ok(_))
                    | Err(Inconclusive::UnplacedSample { .. } | Inconclusive::UnreadPlaces { .. })
            )
        };
        (self.keys.iter()).any(|(of, judged)| *of == key && stands(judged))
    }

    /// Whether `reason` is that of a key that passes, and fails in another reading.
    pub(super) fn doubts(&self, reason: Inconclusive) -> bool {
        let doubts = |judged: &Judged| matches!(judged, Ok(Ok(of)) if of.doubt == Some(reason));
        self.keys.iter().any(|(_, judged)| doubts(judged))
    }

    /// What each retained set holds of its cut, for every key that stands: each captured
    /// entry that an activation names the cut of, with whether the orders of its key all
    /// keep it in the set and whether some do. An entry that none keeps is an exclusion:
    /// an eviction, an expiry or a visibility end, an acknowledged invalidation or a
    /// replacement took it out, or its landing is live-only.
    pub(super) fn retained_set(&self) -> impl Iterator<Item = &Member> {
        self.kept().flat_map(|kept| &kept.claims)
    }

    /// What each key keeps that stands.
    pub(super) fn kept(&self) -> impl Iterator<Item = &Kept> {
        self.keys.iter().filter_map(|(_, judged)| match judged {
            Ok(Ok(kept)) => Some(kept),
            _ => None,
        })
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
                bound = Inconclusive::foremost(bound, kept.doubt);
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
/// outcome that `settled` picks newly covers the entry or lands ahead of it over its version,
/// or `None` where the key has no such order. Such an effect may still have landed for
/// another version of the key.
///
/// # Errors
///
/// The reason of a search that stops, or of a sample that two tenures could hold where such
/// an order stands in one reading of it and none in another.
pub(super) fn sparing(
    rows: &[&Row],
    log: &ActivationLog,
    entry: &Row,
    settled: &dyn Fn(&Row) -> bool,
) -> Result<Option<Vec<Member>>, Inconclusive> {
    let keys = each_key(
        rows,
        log,
        &drops(rows, log),
        (entry.key(), false),
        |orders| {
            orders.doubt = Some(Doubt::Bound);
            orders.sparing(entry.label, settled)
        },
    );
    let judged = keys.into_iter().next().map(|(_, judged)| judged);
    let kept = judged.transpose()?.and_then(Result::ok);
    Ok(kept.map(|kept| kept.claims))
}

/// Whether the visibility end `end` can report a removal that another row made: some order of
/// `entry`'s key has it behind a row that had taken the entry out, where no effect of unknown
/// outcome that `settled` picks did.
///
/// # Errors
///
/// The reason of a search that stops.
pub(super) fn reports(
    rows: &[&Row],
    log: &ActivationLog,
    entry: &Row,
    settled: &dyn Fn(&Row) -> bool,
    end: &Row,
) -> Result<bool, Inconclusive> {
    let mut told = false;
    let keys = each_key(
        rows,
        log,
        &drops(rows, log),
        (entry.key(), false),
        |orders| {
            told |= orders.reports(entry.label, settled, end)?;
            Ok(Ok(Kept::of(Vec::new())))
        },
    );
    let stopped = keys.into_iter().find_map(|(_, judged)| judged.err());
    stopped.map_or(Ok(told), Err)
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
    log: &ActivationLog,
    drops: &[(Activation, Ordinal)],
    (of, account): (Option<KeyId>, bool),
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
    // Whether a row can rest on an effect's sample, and whether it need not, since another
    // tenure can hold that sample or the effect began behind a later activation. An end by
    // expiry can have read it where the effect began
    // ahead of the end's answer, and the order says whether it did ([`Orders::date`]). The
    // key's own rows give an end none: they are operations of the order, whose clock has
    // their seconds. A publication behind the effect does not land where its deadline had
    // passed at the sample.
    let asks = |effect: &Row, row: &Row| {
        let publishes = matches!(row.kind, ActionKind::Publish | ActionKind::Replace);
        let bars = publishes
            && effect.interval().1 < row.interval().0
            && expired(row.deadline, effect.clock);
        let dates = row.ends_by_expiry()
            && effect.key() != row.key()
            && effect.interval().0 <= row.interval().1;
        match log.clock_domain(effect) {
            _ if effect.sample().is_none() || !(bars || dates) => (false, false),
            None => placed(effect, row),
            tenure => (tenure == log.clock_domain(row), false),
        }
    };
    // Whether a sample that an end by expiry can have read was still open at its answer, or
    // stands in no tenure by the rows.
    let beside = |effect: &Row, row: &Row| {
        let open = effect.interval().1 > row.interval().1;
        row.ends_by_expiry()
            && effect.key() != row.key()
            && (open || log.clock_domain(effect).is_none())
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
    let claims = claims(rows, log, drops);
    // The readings that the rows of a key give anything to ask.
    let damaged = rows.iter().any(|row| row.kind == ActionKind::Damaged);
    let doubts = |key: KeyId, ops: &[&Row]| {
        let publishes = |row: &Row| matches!(row.kind, ActionKind::Publish | ActionKind::Replace);
        // An acknowledged publication of the label refuses every other attempt of it.
        let again = ops.iter().filter(|row| publishes(row)).any(|row| {
            let other = |of: &&&Row| publishes(of) && of.label == row.label;
            let attempts = || ops.iter().filter(other);
            attempts().count() > 1 && attempts().all(|of| of.pending_effect())
        });
        let open = ops.iter().any(|row| {
            let mut effects = live.iter();
            effects.any(|effect| beside(effect, row) && asks(effect, row).0)
        });
        let ends = |row: &Row| {
            let kind = matches!(
                row.kind,
                ActionKind::Evict | ActionKind::Expire | ActionKind::VisibilityEnded
            );
            kind && row.records_event()
        };
        // A notice behind an end and a restore of its label in one tenure.
        let notice = ops.iter().any(|notice| {
            let ahead = |row: &Row| {
                let of_it = (row.label, log.tag(row)) == (notice.label, log.tag(notice));
                of_it && row.op != notice.op && row.interval().0 < notice.interval().1
            };
            let mut ahead = live.iter().filter(|row| ahead(row));
            notice.kind == ActionKind::VisibilityEnded
                && ahead.clone().any(|row| ends(row))
                && ahead.any(|row| row.kind == ActionKind::Restore)
        });
        let late = ops.iter().any(|row| {
            let (from, to) = row.interval();
            let mut starts = log.activations().iter().map(|of| of.at.0);
            ends(row) && starts.any(|at| from < at && at < to)
        });
        let mut of_key = claims.iter().filter(|of| of.entry.key() == Some(key));
        let read = damaged && of_key.any(|of| !of.surely);
        let bound = rows
            .iter()
            .any(|row| row.key() == Some(key) && row.is_binding());
        let replied = ops.iter().any(|row| {
            row.kind == ActionKind::Invalidate && sent_behind_a_reply(rows, log, row, log.tag(row))
        });
        let asked = [
            (bound, Doubt::Bound),
            (replied, Doubt::Replied),
            (again, Doubt::Again),
            (open, Doubt::Beside),
            (read, Doubt::Read),
            (notice, Doubt::Notice),
            (late, Doubt::Late),
        ];
        asked.map(|(asks, doubt)| asks.then_some(doubt))
    };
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
            // once for each way to place such samples, as if the rows recorded the tenures.
            // With no such end it is judged without them: they could only refuse a landing,
            // and each can have been read elsewhere.
            let ops = key_ops(&live, &derived, key);
            let open = |effect: &&&Row, row: &Row| asks(effect, row) == (true, true);
            let mut ends = ops.iter().filter(|row| row.ends_by_expiry());
            let rests = ends.find(|end| live.iter().any(|effect| open(&effect, end)));
            // The rows with no clock sample of another key.
            let unread: Vec<Row> = (live.iter().copied())
                .map(|row| {
                    let clock = row.clock.filter(|_| row.key() == Some(key));
                    Row {
                        clock,
                        ..row.clone()
                    }
                })
                .collect();
            let mut judge = |live: &[&Row], doubt| {
                let holds = |effect: &Row, row: &Row| {
                    let (here, elsewhere) = asks(effect, row);
                    let read = doubt != Some(Doubt::Beside) || !beside(effect, row);
                    let wherever = doubt == Some(Doubt::Wherever)
                        && row.ends_by_expiry()
                        && effect.interval().1 < row.interval().1;
                    let lands = doubt == Some(Doubt::Barred) && !row.ends_by_expiry();
                    here && read && !lands && (!elsewhere || wherever)
                };
                let unread: Vec<&Row> = unread.iter().collect();
                let barred = doubt == Some(Doubt::Barred);
                let read = (if barred { &*unread } else { live }, rows, &*restarts);
                let mut orders = orders(read, log, key, &ops, &claims, &drops);
                orders.doubt = doubt;
                orders.date(live, &holds);
                orders.refuse(&|row| live.iter().any(|effect| holds(effect, row)));
                judge(&mut orders)
            };
            let placings = rests.map_or_else(|| Some(Vec::new()), |_| placings(&live, key, log));
            let judged = match (rests, placings) {
                (Some(end), None) => {
                    // What the base rule names at this bound stands, on a loss as on an end.
                    let judged = judge(&live, Some(Doubt::Wherever));
                    let judged = judged.and_then(|one| joined(vec![one]));
                    let unread = |_| Err(Inconclusive::UnreadPlaces { op: end.op });
                    judged.and_then(|judged| judged.map_or_else(|failure| Ok(Err(failure)), unread))
                }
                (_, placings) => {
                    let placings = placings.unwrap_or_default();
                    let placings = placings.iter().map(|live| live.iter().collect());
                    let mut placings: Vec<Vec<&Row>> = placings.collect();
                    if placings.is_empty() {
                        placings.push(live.clone());
                    }
                    let mut read = |doubt| {
                        // A sample that no row places bears out no end for certain, in whichever
                        // tenure it was read.
                        let alone = [live.clone()];
                        let beside = doubt == Some(Doubt::Beside);
                        let ways = if beside { &alone } else { &*placings };
                        let readings = ways.iter().map(|live| judge(live, doubt));
                        readings.collect::<Result<Vec<_>, _>>().and_then(joined)
                    };
                    let judged = read(None);
                    // What a fact row says of one entry is asked in the one reading.
                    let asked = doubts(key, &ops).into_iter().flatten();
                    let judged = asked
                        .filter(|_| of.is_none())
                        .fold(judged, |judged, doubt| match judged {
                            Ok(Ok(kept)) => doubted(kept, doubt, read(Some(doubt))),
                            judged => judged,
                        });
                    // The landings of an attempt leave it out behind such a clock, and that would
                    // settle the account. Its word is kept at unknown on purpose.
                    let barred = |row: &&&Row| {
                        let bars =
                            |effect: &&&Row| effect.key() != Some(key) && asks(effect, row).0;
                        row.pending_effect()
                            && !row.ends_by_expiry()
                            && live.iter().any(|of| bars(&of))
                    };
                    match judged {
                        Ok(Ok(kept)) if account && ops.iter().any(|row| barred(&row)) => {
                            Ok(Ok(match judge(&live, Some(Doubt::Barred)) {
                                Ok(Ok(other)) => kept.in_doubt(&other),
                                _ => kept,
                            }))
                        }
                        judged => judged,
                    }
                }
            };
            keys.push((key, judged));
        }
    }
    keys
}

/// The captured entries that each activation is judged on: those that its cut
/// captured ahead of it, and none where its own tenure dropped the cut.
fn claims<'r>(
    rows: &[&'r Row],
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
            let restored = rows.iter().any(|row| {
                row.kind == ActionKind::Restore
                    && row.records_event()
                    && log.tag(row) == activation.tenure
                    && row.cut == Some(cut)
                    && row.key() == entry.key()
                    && row.label == entry.label
            });
            claims.push(Claim {
                activation: index,
                entry,
                restored,
                excused: excused(rows, log, activation, entry, (&captured, false)),
                surely: excused(rows, log, activation, entry, (&captured, true)),
            });
        }
    }
    claims
}

/// Whether damage accounts for the loss of `entry` where `activation` is held to the
/// captures `held` of its cut. Fewer captures witness for fewer reads, so what is
/// excused beside some captures is excused beside a part of them. `surely` asks whether
/// the excuse stands also where what nobody can tell speaks against it ([`Doubt::Read`]).
pub(super) fn excused(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    entry: &Row,
    (held, surely): (&[&Row], bool),
) -> bool {
    let refused = refusals(rows, log, activation);
    let answered = answered_by(log, activation);
    damaged_before(
        rows,
        log,
        activation,
        entry.responded,
        &answered,
        |row, all| {
            row.damaged_unit.is_none()
                || damages(
                    rows,
                    log,
                    activation,
                    &refused,
                    row,
                    all,
                    (entry, held, surely),
                )
        },
    )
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
    let answered = answered_by(log, activation);
    if dropped.is_some()
        || damaged_before(
            rows,
            log,
            activation,
            Some(captured),
            &answered,
            whole_volume,
        )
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
