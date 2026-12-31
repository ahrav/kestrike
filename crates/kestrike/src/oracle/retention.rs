//! Retained sets across host loss. An activation that names a cut recovers
//! the entries that cut captured before it. A captured entry leaves the
//! retained set when the history places, below the activated tenure, an
//! acknowledged invalidation that covers it or an acknowledged publication
//! of another label of its key that takes effect after the entry's, at any
//! response ordinal, or a recorded expiry, logical eviction or visibility
//! end of it after
//! its capture and before the activation. An
//! invalidation that the activated tenure linearizes removes it as well
//! where that tenure never
//! restores the entry. An entry such an invalidation or publication
//! leaves in only some legal orders, or that a cancelled or timed-out one
//! that may still land may cover or supersede, is optional. Every required
//! entry is restored in the activated tenure from that cut unless a damage
//! row recorded before the tenure's first answered lookup names one of its units, the
//! whole volume, or a journal block that a refusal of the tenure's load of the
//! cut names ([`refusals`]); an eviction of it in that tenure that may have
//! taken effect ahead of the tenure's first
//! restore is a stale refusal standing in for a recorded eviction
//! ([`refuses_at_recovery`]). A restore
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
//! invalidation in the activated tenure counts anywhere in a tenure that
//! never restores the entry. In one that restores it, an invalidation ahead
//! of the restore would leave the restore a covered version, so none counts
//! there.
//! A cut record before an activation records that the activated cut
//! exists, whatever entries it holds: the activation's retained set is what
//! that cut captured, which may be nothing. A cut record is no capture: it
//! names no entry, so a cold start after cut records alone replaces no
//! retained cut.
//! A harness that judges a history by groups of keys marks in each group the
//! place of a tenure's first restore from its cut where another group holds
//! the restored key, by a cut record that carries the tenure behind its
//! activation ([`marks_first_restore`]). The mark tells an early eviction
//! from a late one as the restore does in the whole history. It captures
//! and restores no entry.
//! After a capture, `judge_cold_start` rejects an activation that names no cut or names a cut with neither a matching capture nor a prior cut record, even when every later lookup misses. Whole-volume damage recorded at or below the activation's tenure, after the latest capture before the activation and before the first lookup the activation's tenure answers, admits either case. For an activation that names no cut, [`behind_drop`] can also admit the cold start.
//! Each judged
//! required entry activates the restart obligation. A row whose outcome
//! carries no information records no removal, restore, capture, cut, damage
//! or activation. A damage row naming one of an entry's units stops
//! excusing the entry once that unit was read
//! whole after it: a later restore of the entry for the row unit, a complete
//! delivery whose lookup began after the damage for the payload unit, each
//! before the judged activation or, for a restore, in its tenure. A row
//! naming the whole volume is never retired.
//! A restore reads the row unit on which the restore's cut captured the
//! entry, so a restore retires row-unit damage only when that cut captured
//! the entry on the damaged unit.
//!
//! A captured entry is live-only at an activation when a publication of its
//! key and label that carries the script's provider witness
//! ([`UntrustedReading`](super::ids::UntrustedReading)) may have been the one
//! its cut captured, and none without the witness may. The
//! witness says that the provider the script gave the publishing tenure read
//! untrusted there, so the publication stored no portable expiry and no load
//! can honor its deadline. Such an entry is outside that activation's
//! retained set, so its omission passes, and a restore of it in the
//! activated tenure from the activated cut fails.
//!
//! The key search decides which publication the cut captured, with the
//! witness and without it, beside a witnessed one or none ([`owed`]):
//! one invoked ahead of the capture's response, in the tenure of the capture
//! or below it, that some legal order of the key's live
//! operations lands with every other publication of the label refused
//! ([`lands_alone`]). The search orders the key's operations of every tenure
//! and no capture, so the bound by the capture stands beside it ([`held`]).
//! That
//! publication must explain each use of the label that the history
//! records: a restore, a hit, an expired lookup, an expiry or an eviction. A
//! use it cannot explain shows that another publication landed, since a
//! label publishes once. A clock sample that fits no segment of the
//! publication rules it out, as does an invalidation that covers it ahead of
//! a use or revokes its fill, whichever row shows that the invalidation took
//! hold (`Retained::WitnessOnTheUncoveredLanding`). An acknowledged
//! publication, and the one publication of a label that a row uses, landed
//! in every legal order, and neither asks the search.
//!
//! Where no publication lands, the history names no origin of the capture.
//! The capture then stands for the publication that landed, at a version no
//! row names ([`Capture::removed`]): the tenure must restore the entry unless
//! an effect may have removed it. The entry is live-only in one case alone
//! ([`unsupplied_use`]): the capture names a publication of the history, or
//! an acknowledged invalidation with no version stands behind it below the
//! tenure and takes out whatever it captured,
//! the tenure reads the label, by a hit or an expired lookup, or records
//! its expiry, with no acknowledged publication that supplies that row and
//! no cancelled or timed-out one that lands alone, and
//! restores it nowhere from the cut, beside a publication
//! with the witness behind the capture in the capture's own tenure, whose
//! sample fits, and none without the witness there that an acknowledged
//! invalidation leaves uncovered, which the certified
//! suffix could hold. Nothing but that publication explains the row, and no
//! load holds it, so the row fails as a use of a live-only entry, whatever
//! excuses the missing restore. A use of
//! the label shows that a timed-out effect did not remove the entry, unless
//! an acknowledged invalidation covers the entry ahead of the use.
//!
//! A publication without the witness that lands keeps
//! the entry under the rules above, which require it unless an effect
//! removes it. The removal is read with that publication landed, and it
//! counts only where one legal order lands the publication and places the
//! effect where it removes the entry ([`Capture::effects`]): a publication of
//! another label or an unversioned invalidation behind the publication, an
//! interval invalidation of its version anywhere. So a use of the label
//! behind a timed-out invalidation shows that the invalidation did not take
//! hold, whether real time or the clock places the use behind it, and a use
//! of another label shows which attempt at that label landed, and when.
//! Effects that may have
//! removed the entry under each such publication excuse its omission and
//! leave a restore of it standing, since one of them explains the restore.
//!
//! A use of a live-only entry's key and label in the activated tenure shows
//! that the tenure held the member, and fails as a restore of it whether or
//! not a restore row records it (`Retained::LiveOnlyRead`): a hit, an
//! expired lookup, a recorded expiry, a visibility end, recorded or implied
//! by a slot's release that names the key, the label and a cause, or a
//! logical
//! eviction whose interval starts behind the tenure's first restore from
//! the cut: at its invocation, or at its response where the history
//! records no invocation. A
//! visibility end is a notice and no removal by itself. It selects a
//! resident label or reports what took the label out before it, so it shows
//! the member unless one legal order lands a witnessed publication of the cut
//! and holds an earlier refusal or cover ahead of the end
//! ([`judge_live_only`]). One order has to excuse every visibility end of the
//! entry together: where only separate orders excuse them, each legal order
//! holds an end that selected the member. The use stands where a publication
//! that takes hold in the activated tenure, with the witness or without it,
//! lands alone in the same search and so explains it. A publication that
//! takes hold above the activated tenure explains no use of that tenure. An
//! eviction whose interval starts ahead of that first restore's response, or in a tenure
//! that restores nothing from the cut, is a refusal at recovery, and records
//! the omission the class asks for, unless a fill that stays current past the
//! restore holds the eviction behind it ([`refuses_at_recovery`]). So is a
//! visibility end by eviction
//! there. The order that places either ahead of the restore lands a witnessed
//! publication that the cut can hold, so a cover of another publication of
//! the label makes no end by eviction a refusal of the entry. A recovery
//! refuses no entry by an expiry, by collision collateral
//! or by the end of a grace: a visibility end by one of the three shows the
//! member ahead of the first restore and in a tenure that restores nothing
//! as it does behind the restore.
//!
//! Below the activated tenure and behind the capture, a visibility end by
//! collision collateral or by the end of a grace removes the entry as an
//! eviction does, unless it may report a removal recorded ahead of the
//! capture ([`ends_residence`]).
//!
//! Within one activation, what explains two labels of one key has to hold in
//! one legal order. It
//! covers each live-only label that the activated tenure uses, by a
//! publication of that tenure, and each label it restores, by a publication
//! without the witness that the cut can hold. Another captured label that
//! the tenure uses with no restore stands on either. It covers as well each
//! live-only label whose visibility ends in the tenure are all excused: by a
//! witnessed publication of the cut beside the refusal or the cover that the
//! ends report, or by a publication of the tenure, which the ends then
//! select. Another captured label takes such an order as well where its rows
//! in the tenure are refusals and excused ends alone, since its witnessed
//! publication may be the cut's. Where
//! no order holds such an explanation for both, the later of the two rows
//! shows a live-only entry. The rule on a dropped cut reads two hits of a
//! later tenure in the same way ([`revived`]). A label that the cut did not
//! capture, and one that no row of the tenure uses, restores or ends,
//! constrains neither.
//!
//! A publication that takes hold above the tenure of the capture is not
//! the one that cut captured, whether the activated tenure published it or a
//! tenure that activated from the same cut before it did. So it counts on
//! neither side: its witness
//! makes no entry live-only, it keeps no entry required, and it lets no
//! restore of a live-only one stand. Three shapes follow. An entry with no
//! witness that an acknowledged invalidation removes below the activated
//! tenure is owed nothing, though a tenure above the capture's publishes its
//! key and label again, timed out or acknowledged. A witnessed publication
//! that takes hold in the
//! activated tenure excuses no entry the cut captured from an unwitnessed
//! publication below it; the retained-set table registers this shape as
//! `Retained::WitnessOnALaterPublication`. A cancelled or timed-out
//! publication without the witness that may take hold in the activated
//! tenure keeps no entry required whose publications below it, one or more,
//! each carry the witness, which the table registers as
//! `Retained::WitnessBelowALaterLanding`, and lets no restore stand of an
//! entry that is live-only beside a covered publication without the
//! witness (`Retained::WitnessOnTheUncoveredLandingBelowALaterLanding`).
//! The bound by the capture is each capture row's own. An attempt whose
//! interval holds the capture may have landed ahead of it and counts. One
//! invoked behind the capture's response is what that row did not capture,
//! and it counts on neither side of the entry as one above the tenure does.
//! A recovery can still hold it, by the certified suffix that it replays or
//! by a later capture row of the same cut. So a later capture row reads it
//! as its own, an effect behind the capture still removes the entry, and an
//! acknowledged publication behind the capture still explains a use. A
//! recorded end of the label below the activated tenure, behind the
//! capture and ahead of the activation, stays recorded beside such a
//! publication: an eviction, an expiry, the visibility end of either, or
//! a visibility end by collision collateral or by the end of a grace that
//! reports no earlier end ([`ends_residence`]) ended the label, whichever
//! publication it selected ([`ended_below`]). An end of an earlier tenure
//! than the capture's stands ahead of the capture, whenever its notice
//! closes. A restore of the label behind an end can undo it ([`undone`]).
//! No restore undoes an expiry or the visibility end of one: the deadline
//! stays passed. A restore undoes an eviction, the visibility end of one,
//! the end of a grace or collision collateral, unless it may have brought
//! another publication of the label: a later one without the witness,
//! below the restoring tenure, that the entry's cut cannot hold. Where it
//! may have, the end counts, and the key is undecided where the entry
//! would be owed with the end undone ([`judge_retention`]). A
//! cancelled or timed-out one in the capture's tenure explains no hit, no
//! expired lookup, no expiry and no restore: the
//! capture shows that the label had landed, so the attempt can only be
//! refused, and a hit behind both is the captured entry's
//! (`Retained::PublishedAgainAfterInvalidation`). It explains an eviction
//! in one of the two readings of an eviction that can be a recovery's
//! refusal ([`owed`]). The rules above read each
//! removing effect below the activated tenure, so
//! one cut can read differently at two activations.
//!
//! [`segments`] is the filter ahead of the search, which refuses each
//! publication that the filter refuses. For a cancelled or timed-out one it
//! reads the fill's segment, the landings, an acknowledged invalidation that
//! revoked the fill and an acknowledged publication of the label. It reads a
//! completed hit's clock sample as a bound on the landings and never as
//! proof that the hit's label already landed, which is the search's to
//! decide. An
//! acknowledged publication of the label refuses every cancelled or
//! timed-out publication of it, in whichever tenure. One that the cut
//! cannot hold would leave it no publication to hold, so the entry is
//! read with it refused and with the uses that it explains recorded as
//! nothing ([`reading`]). With no witnessed publication of the key that the
//! cut can hold, the entry is required while a publication that lands in
//! that reading keeps it. Beside such a witness the label is read twice,
//! once for the cut and once for the later publication, and the key is
//! undecided ([`owed`]).
//!
//! What the check leaves:
//!
//! - Where no publication lands, the search says which cancelled or
//!   timed-out effects can take hold at all. It has no publication to place
//!   one beside, so the rules above say whether one removes the entry.
//! - Each omitted entry of a key is classed by a search of its own. No one
//!   legal order need join two omissions, or an omission and another
//!   label's use or restore.
//! - The key search holds no capture row, so a publication of the activated
//!   tenure can explain a use of a label that the cut already holds, a
//!   publication that is open across a capture is not held to land ahead of
//!   it, and an attempt at the key's other label behind that label's own
//!   capture is read as one that may have superseded the entry.
//! - A use of the captured label shows here that a cover took no hold,
//!   and the omission fails, as a loss or with an
//!   eviction as the stale refusal, where a pass may be due:
//!   - an attempt behind the cover, by the capture's tenure or by the
//!     activated one, could be that use's in an order in which the cover
//!     landed;
//!   - a later tenure's restore from a cut taken behind such an attempt
//!     could be that attempt's;
//!   - the cover is an acknowledged invalidation with no version that
//!     overlaps the captured version's attempt, and a timed-out attempt
//!     behind its landing is what the activated tenure hits;
//!   - the capture's own tenure covers the entry's version for certain by
//!     an acknowledged invalidation and then hits the label itself: an
//!     attempt of its own behind the cover is what it serves, and the hit
//!     is read as the entry's. Where the hit is the activated tenure's, a
//!     failure is due (`Retained::PublishedAgainAfterInvalidation`).
//! - A key can be undecided: no one legal order says which publication a
//!   row of its captured label names. Beside a witnessed publication that
//!   the cut can hold, of a captured label of the key:
//!   - the label has an acknowledged publication that the cut cannot hold;
//!   - a cancelled or timed-out publication that the cut cannot hold stands
//!     ahead of a use of the label, where the activated tenure restores the
//!     label or the publication stands below that tenure, or ahead of a use
//!     or a restore that leaves the cut's own publications no order.
//!
//!   Where any cut that captured a label of the key, ahead of the judged
//!   activation or behind it, can hold a witnessed publication of it:
//!   - an earlier tenure that activated from a cut restores, uses or ends a
//!     label of the key that some cut captured, and an invalidation or a
//!     publication of the key is cancelled or timed out, but for the one
//!     publication of a captured label.
//!
//!   With any witness of the cut or none:
//!   - an acknowledged publication with the witness that the cut cannot
//!     hold stands below the activated tenure, and that tenure uses or
//!     restores the label;
//!   - the activated tenure restores or uses the label on no publication
//!     that the cut can hold: none of them lands in the rows at or below
//!     that tenure, read without its own invalidations of the key where
//!     every later publication that counts is its own, but for an
//!     acknowledged one ahead of its restore of the label from the cut; or
//!     the capture names no publication and an acknowledged invalidation
//!     with no version stands behind it below that tenure. Beside that
//!     stands a publication that the cut cannot hold: one invoked ahead of
//!     the restore; one with the witness between the capture's tenure and
//!     the activated one ahead of the use; or, for a restore and a use
//!     alike, a cancelled or timed-out one without the witness, of the
//!     capture's tenure or of one between, that was invoked ahead of the
//!     answer of an acknowledged invalidation which takes a publication of
//!     the cut out, and that no acknowledged invalidation covers for
//!     certain: the label stood when it was made. So a restore from the cut
//!     behind the tenure's own acknowledged cover is undecided, and so is a
//!     row that only such a publication could supply. An acknowledged
//!     publication without the witness supplies both, and one in the
//!     capture's own tenure is no such publication; neither is a cancelled
//!     or timed-out one there that was invoked behind that answer: the
//!     certified suffix can hold it;
//!   - what excuses the missing restore of a label supplies no use of it.
//!     Beside a publication of the label with the witness behind the
//!     capture in the capture's own tenure, and none without the witness
//!     there that an acknowledged invalidation leaves uncovered, the
//!     tenure names the label, in a row that no acknowledged publication
//!     of it supplies and no cancelled or timed-out one that lands alone,
//!     and restores it nowhere from the cut: damage
//!     excuses the restore of a required entry; or no publication that the
//!     cut can hold lands, and the capture names none behind no
//!     acknowledged invalidation with no version, or visibility ends
//!     or an eviction behind the tenure's first restore alone name the
//!     label there. Or a cancelled or timed-out publication without the
//!     witness stands there that no acknowledged invalidation covers for
//!     certain, and no acknowledged one without the witness: it could
//!     supply the row by the certified suffix, no row shows that a load
//!     brought it, and an effect or damage excuses the missing restore,
//!     with a witnessed publication behind the capture or with none;
//!   - an eviction of the label can be a recovery's refusal, and the
//!     entry's class with the eviction recorded is another
//!     than its class with the eviction set aside beside a publication
//!     that the cut cannot hold ([`owed`]). The eviction refuses the cut's
//!     entry or evicts that publication, and no row says which. Beside an
//!     acknowledged publication that the cut cannot hold the eviction is
//!     recorded in neither reading: that publication explains it, and the
//!     class is one. In either reading a cancelled or timed-out
//!     invalidation, or an acknowledged one whose window overlaps the
//!     publication, excuses the omission only where some legal order of
//!     the rows as they stand lands it where it removes the entry
//!     ([`Capture::stands`]). So the key
//!     is undecided where a pass is due, as behind a cover that took the
//!     cut's version out and left a publication for the tenure to evict.
//!     The stale refusal may be due where the key is undecided: a
//!     plain attempt that ended ahead of that cover met the cut's version
//!     standing, and whether it could land is left open.
//!     The place of an
//!     eviction is read by the start of its interval, so one that a fill
//!     holds behind the tenure's first restore is read both ways as well;
//!   - a label was attempted again behind what took its earlier
//!     publication out, and the readings of the rows part
//!     ([`judge_retention`]). The key search lands a label once, so as the
//!     rows stand the later attempt is refused, though it may have landed
//!     behind a recorded end of the label, a cover of the earlier
//!     publication, acknowledged or not, or a cold start. Each such point
//!     gives a
//!     reading in which the
//!     earlier publication is refused, and a verdict stands where every
//!     reading gives it. Or a restore behind an eviction or a notice may
//!     have brought another publication, or a restore of the end's own
//!     tenure overlaps the end, so that it is open whether the
//!     end was undone. Or an end of the label was invoked ahead of an
//!     activation from a cut and answers behind it, so that it is open
//!     whether it took effect below that activation.
//!
//!   In each of these:
//!   - the verdict is Inconclusive and never a pass;
//!   - a history that is due a pass reads undecided as well, and so does
//!     one that is due a failure;
//!   - an omission that would be a loss by itself is not reported, and
//!     neither is a use of a live-only entry;
//!   - a restore still fails where every publication of its label below
//!     the activated tenure carries the witness and the cut can hold one
//!     that lands, and where an acknowledged invalidation below that tenure
//!     covers every publication that the cut can hold and every later
//!     publication carries the witness or is covered as well. Neither
//!     holds where the label was attempted again and a reading sets that
//!     restore, or the publication that it stood on, aside: where that
//!     reading passes, the key is undecided. Where an
//!     eviction is read both ways, it fails where both readings condemn
//!     it; where the two part, the key is undecided.
//! - The preservation account reads the rows as they stand alone. Where
//!   `check` passes and a point gives a reading of a label that was
//!   attempted again, the account of that key is withheld: no entry of
//!   the key is a member, a revived exclusion or an unknown one there.
//!   Where no key that is not withheld has a revived exclusion or an
//!   unserved member that no damage excuses, the account answers
//!   `Inconclusive::Republished` with the first reading's row. A restore
//!   of an entry of the withheld key that a recorded exclusion rules out
//!   is passed over as well, and the account is undecided where the
//!   revived exclusion is due in every reading. Where no point
//!   gives a reading, as behind a capture of the label into a named cut
//!   where the judged tenure records a row of the label, the account
//!   runs as the rows stand, also where a restore is in doubt or an end
//!   answers behind an activation: it can still fail or name an unknown
//!   exclusion.
//! - The readings of a label that was attempted again are taken one at a
//!   time: two labels that each have a point are not read together, neither
//!   are two points of one label, and the reading of a restore in doubt is
//!   joined with no point. So where two keys, two labels of one key, or
//!   two points of one label each fail on their own as the rows stand,
//!   the failure
//!   stands though each may be due a pass: every reading still fails at
//!   the other one. A pass stands as well where every single reading
//!   passes and the joined one, which is not asked, would fail. No case
//!   holds a search that stops in another reading alone.
//! - A publication of another label of the key, acknowledged, cancelled or
//!   timed out, and the start
//!   of a tenure from a cut take an earlier publication out as well. They
//!   are points where the earlier publication is cancelled or timed out,
//!   as a cancelled or timed-out cover is, and nowhere else: beside an
//!   acknowledged earlier publication the later attempt stays refused.
//!   An omission passes there where a loss is due, and a failure stays:
//!   the capture's tenure acknowledges
//!   the label with the witness and the key's other label, and times out
//!   an attempt at the label without the witness; the cut captures the
//!   label, and the next tenure's restore or hit of it fails where a pass
//!   may be due.
//! - Behind a capture of the label into a cut that some activation names,
//!   a point is asked for a failure where every
//!   publication that its reading refuses is cancelled or timed out, the
//!   failure is no revived exclusion, and a named cut
//!   captured the label behind the later attempt or the failure names
//!   another label of the key. Where the rows as they stand pass it is
//!   asked for an omission alone, and only where every publication that
//!   its reading refuses is cancelled or timed out. The judged
//!   activation is the last one whose cut, as it was activated, held a
//!   capture of the label that did not end ahead of the point. That cut
//!   held a capture of the label that opened behind the later attempt's
//!   start; its tenure records no row of the label, a lookup that
//!   acquired the label's entry among them; no recorded drop names that
//!   cut, also one that the rule of a dropped cut would not count; and
//!   no invalidation that reaches the later attempt's version stands
//!   behind that attempt or overlaps it, acknowledged, cancelled or
//!   timed out. So behind
//!   an eviction between two attempts, where a second cut holds the later
//!   one and a cover of the earlier alone stands, the omission is
//!   undecided where a loss is due. The reading that is asked for the
//!   omission is judged on every activation and can fail at an earlier
//!   one, where the key is undecided though a pass is due, in two forms
//!   in which an earlier tenure restored the label from an earlier cut.
//!   Where a cut that nothing activates captured an entry ahead of that
//!   cut's capture of the label, the reading sets the capture aside, and
//!   the earlier activation reads as one of a cut that no capture
//!   recorded. Where a later tenure activates the earlier cut again, its
//!   capture stays recorded, the earlier tenure's restore records
//!   nothing, and the reading reports a loss at that tenure. Where the
//!   judged tenure records a
//!   row of the label, where its cut was dropped, or where such an
//!   invalidation stands, no point is asked on a pass, and the pass
//!   stands where a loss may be due. Among the forms that still fail in both
//!   readings where a pass may be due: the first cut held the label alone
//!   while an earlier cut captured something, so that its activation
//!   reads as one of a cut that no capture recorded; a tenure restored
//!   the label from the first cut behind the later attempt; the first
//!   cut is activated again behind the failing row, or the failing cut
//!   captured the label ahead of the point as well, so that its capture
//!   stays recorded; and the failing cut is activated twice behind its
//!   capture, where the second activation alone fails.
//! - A restore ahead of a point is set aside with the other rows of the
//!   label, also where it names a cut that captured nothing of the label:
//!   that restore's failure turns undecided where a later attempt may
//!   have landed behind the point.
//! - A publication that opened inside the window of an invalidation with
//!   no version is
//!   refused in that point's reading for a failure alone: where the rows
//!   as they stand pass the omission behind the invalidation, a loss may
//!   be due. Inside a cover with a range of versions it is refused where the
//!   rows as they stand pass as well. A later attempt counts only where
//!   it can land below an
//!   activation from a cut.
//! - A cancelled or timed-out invalidation of the key that a live row
//!   shows to have taken no hold, forced out of every segment where it
//!   could land as the rows stand, need not reach the later attempt. Each
//!   point gives one copy of its reading more, in which every such cover
//!   of the key records nothing, all of them together: in the point's own
//!   reading the row that shows it may record nothing. Only where the two
//!   copies part is the key undecided, as where the rows as they stand
//!   refuse the later attempt and pass the omission and a loss is due.
//! - An end of a label that was invoked ahead of an activation from a cut
//!   and answers behind it ends no residence below that activation as the
//!   rows stand ([`ended_below`]). One reading more moves the end's
//!   response to stand just ahead of the activation and asks again
//!   ([`answered_behind`]). Where
//!   the two part the key is undecided: a pass is due where the end took
//!   effect in its own tenure, and a loss where a row shows that it took
//!   effect behind the activation. An end that is open across the capture
//!   as well stays uncounted where the moved response does not stand
//!   behind the capture's, and the loss stands where a pass may be due.
//!   Such ends are tried one at a time: where two captured entries each
//!   have one, every reading loses the other entry, and the failure
//!   stands.
//! - An acknowledged publication behind the capture refuses every other
//!   publication of its label in the reading of the key's other label as
//!   well. An entry that the captured one superseded is then required, and
//!   its omission fails where a pass may be due.
//! - Of two attempts at a label without the witness ahead of its capture,
//!   either may be the one that landed. Behind a certain cover of one of
//!   the two alone the entry stays required, and its omission fails, though
//!   an order in which the cut captured the covered one bears the omission
//!   out.
//! - The joint order is asked inside one activation. Without a witness in
//!   any cut that captured a label of the key, nothing joins what two
//!   activations show, an excused end or an omission of one and a restore
//!   or an omission of another. So where one tenure restores a label
//!   behind an attempt of its own and a timed-out cover, and the next ends
//!   another label that a later cut captured with it, the key is
//!   undecided where a loss of that label is due: the restored label was
//!   attempted again, and a point is asked for the next tenure's omission
//!   of it. Beside a witness as well, nothing
//!   joins an omission of one activation with a row or an omission of the
//!   next where the earlier tenure restores, uses and ends nothing of the
//!   key. Where an eviction behind a later tenure's own first restore alone
//!   names a label whose publications ahead of the capture an invalidation
//!   covers for certain, that later tenure's row counts as a use, and the
//!   history fails where the same rows in the first tenure read undecided.
//!   That failure names the capture as lost in the first activation,
//!   though an acknowledged cover excuses that omission: the row that is
//!   due a verdict is the later tenure's.
//! - A use of a label that the cut did not capture is asked nothing. A hit
//!   of a label whose one publication carries the witness, which no load
//!   holds, passes.
//! - An eviction counts behind the capture by its response. Where a fill
//!   of the key is current across that response, the
//!   eviction took effect ahead of the fill; where the capture stands
//!   behind the fill, the omission passes where a loss is due.
//! - The visibility end of an eviction that closes behind the capture
//!   reads as a new end: the omission passes where a loss is due. A notice
//!   of an eviction that the restore which undid the eviction overlaps
//!   reads as a new end, and the key is undecided where a loss is due.
//!   One that opens and closes behind that restore passes where a loss is
//!   due.
//! - An expiry counts though the deadline that passed was a later
//!   attempt's and the captured version has none: no restore undoes it,
//!   and the omission by the next tenure passes where a loss is due.
//! - An acknowledged publication of a captured label that was invoked
//!   behind the capture's response: the cut's entry landed, and the label
//!   was published again. A running cache can have that order of events,
//!   and the key search, which lands a label once, cannot write it down.
//!   The verdict on the cut's member holds all the same: an effect took
//!   out what the cut held, or it did not reach it. For a capture that
//!   names no version, that an invalidation of versions did not reach it
//!   is this check's convention: behind an acknowledged cover of versions
//!   the omission is a loss. A restore or a hit of the label there fails
//!   by the key's own rule, where no later publication of the label
//!   supplies the row either. A history in which a row uses the cut's
//!   version and the label is then acknowledged again fails by the key's
//!   own rule.
//! - The refused copy of a cancelled or timed-out attempt whose tenure was
//!   open leaves its clock sample off ([`refused`]). Where that sample
//!   alone places a hit behind a timed-out cover, the reading lands the
//!   cover, the rows as they stand are not asked, and the omission passes
//!   where a loss is due.
//! - A search that stops at its bound leaves the entry neither required nor
//!   live-only. Where the class turns on its answer, its reason is the
//!   verdict unless a judgment fails: it is Inconclusive and never a pass.
//! - A mark is a cut record to the rule that admits a cold start behind a
//!   drop ([`behind_drop`]). One that lies between another tenure's drop and
//!   a cold start ends the admission in a group's history, where the whole
//!   history, which holds the restore in its place, passes.
//!
//! [`dropped_by`] counts a `Dropped` row that records its event as the drop of an activation's cut when the row carries that activation's tenure and cut, a `load_cause` of `LoadCause::Saved` or `LoadCause::Limit`, and a response ordinal after that activation and before the next activation, if there is one.
//! [`dropped_by`] returns `None` for an activation whose tenure used its cut ([`uses_cut`]) by a row that carries information: a restore from the activation's cut or the mark in its first restore's place, a live lookup, eviction, expiry, visibility end, publication, replacement or invalidation, or an acknowledged live fill.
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
    ConstraintsOf, Derived, Start, constraints, key_ops, landings, placements, sample_before_in,
};
use super::coverage::Cover;
use super::history::History;
use super::ids::{ClockSample, CutId, KeyId, Label, OpId, Ordinal, Tenure};
use super::key_model::expired;
use super::ledger::EXCLUSION_REVIVED;
use super::obligation::Obligation;
use super::outcome::{LoadCause, NoInformation, Outcome, VisibilityCause};
use super::row::Row;
use super::search::linearize;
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

/// Whether `row` uses `label` of `key`: it selects the label or ends its
/// visibility, either of which the key model admits for a published label
/// alone.
fn names_label(row: &Row, key: Option<KeyId>, label: Option<Label>) -> bool {
    let ended = row.kind == ActionKind::VisibilityEnded && row.records_event() && row.key() == key;
    (selects_published(row, key) || ended) && row.label == label
}

/// A hit or expired lookup, recorded restore, or recorded expiry or
/// eviction of a label with a publication that may take hold, covered by
/// invalidation `row`, rules out `row` taking effect in `segment` when the
/// use belongs to a later tenure, which coverage survives into, or starts
/// in `segment` after `row`'s landing window ends: each selects its label
/// uncovered. An attempt whose sample fits no clock of its segment
/// ([`sampled_in`]) takes no hold and explains no use. With `covered`, the
/// use rules out `row` covering `covered`
/// in `segment`, where every publication of the segment before `covered`
/// counts as covered. A captured entry in the place of `covered` explains
/// each use of its label, as the publication the cut captured does.
fn omission_forced(
    rows: &[&Row],
    row: &Row,
    segment: Tenure,
    log: &ActivationLog,
    covered: Option<&Row>,
) -> bool {
    let covered_in = covered
        .map(|covered| segments(rows, covered, log).map_or(log.domain(covered), |(low, _)| low));
    rows.iter().any(|used| {
        if !selects_published(used, row.key()) {
            return false;
        }
        let used_in = log.tag(used);
        let later =
            used_in > segment || (used_in == segment && row.interval().1 < used.interval().0);
        if !later {
            return false;
        }
        let captured = covered
            .filter(|covered| covered.kind == ActionKind::Captured && covered.label == used.label);
        let captured = captured.map(|entry| (entry, (log.tag(entry), log.tag(entry))));
        let mut explaining = rows
            .iter()
            .copied()
            .filter(|publication| {
                matches!(publication.kind, ActionKind::Publish | ActionKind::Replace)
                    && publication.key() == row.key()
                    && publication.label == used.label
            })
            .filter_map(|publication| Some((publication, segments(rows, publication, log)?)))
            .filter(|&(publication, (low, _))| {
                sampled_in(rows, log, publication, low)
                    && (low < used_in
                        || (low == used_in && publication.interval().0 < used.interval().1))
            })
            .chain(captured)
            .peekable();
        explaining.peek().is_some()
            && explaining.all(|(publication, (_, high))| match row.covers {
                Some(cover) => cover.contains(publication.version),
                None => {
                    covered.is_some_and(|covered| {
                        std::ptr::eq(covered, publication)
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

/// The segments in which invalidation `row` removes the entry `published`
/// published from the retained set of `tenure`'s activation: in a landing
/// later uses leave open with that entry covered, `row` lands below
/// `tenure`, or in it ahead of `before` where that names an ordinal, and
/// covers the entry there. An
/// interval covers the versions it contains; an unversioned invalidation
/// covers the labels present when it takes effect.
fn invalidated(
    rows: &[&Row],
    row: &Row,
    published: &Row,
    tenure: Tenure,
    before: Option<Ordinal>,
    log: &ActivationLog,
) -> Vec<Tenure> {
    let mut landings: Vec<Tenure> = if row.outcome == Some(Outcome::Acknowledged) {
        let own = log.domain(row);
        (!omission_forced(rows, row, own, log, Some(published)))
            .then_some(own)
            .into_iter()
            .collect()
    } else {
        open_landings(rows, row, log, Some(published))
    };
    landings.retain(|&segment| {
        let placed = segment < tenure
            || (segment == tenure && before.is_none_or(|bound| row.interval().0 < bound.0));
        placed
            && match row.covers {
                Some(cover) => cover.contains(published.version),
                None => after_in(rows, row, published, segment, log),
            }
    });
    landings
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
    /// An omission: the entry is live-only, and a restore of it fails. So
    /// is an entry none of whose named publications lands, where nothing
    /// that a load can hold supplies the tenure's read of its label
    /// ([`unsupplied_use`]).
    Omission,
    /// No class, for one of the first seven reasons of the module's list
    /// ([`owed`]); where damage excuses a required entry, the sixth leaves
    /// the class and is `judge_cut`'s, and the eighth is
    /// [`judge_retention`]'s. Beside a witnessed
    /// publication of a captured label that the cut can hold, a captured
    /// label of the entry's key has an acknowledged publication that the
    /// cut cannot hold; or a cancelled or timed-out one stands ahead of a
    /// use of it. Beside a witness that any cut of the key can hold, an
    /// earlier activated tenure restores, uses or ends a captured label of
    /// the key while something of the key is open
    /// ([`Capture::used_below`]). With any witness or none, an acknowledged
    /// publication with the witness stands below an activated tenure that
    /// uses or restores its label; a row of the activated tenure stands
    /// on no publication that the cut can hold, beside one that it cannot
    /// ([`Capture::unfounded`]); or nothing that a load is shown to hold
    /// supplies a row of the label, where the capture names no publication
    /// behind no acknowledged invalidation with no version, ends alone
    /// name the label, or a cancelled or timed-out publication without the
    /// witness alone could supply the row behind what excuses the missing
    /// restore ([`unsupplied_use`]); or an eviction that can be a
    /// recovery's refusal leaves the entry one class where it is recorded
    /// and another where it is set aside ([`owed`]). The
    /// entry is neither
    /// required nor live-only, no row of its key shows a live-only entry,
    /// and the verdict is [`Inconclusive::Republished`] unless a judgment
    /// fails.
    Undecided,
    /// Undecided as [`Owed::Undecided`] is, but for a restore: every
    /// publication of the label that takes hold below the activated tenure
    /// carries the witness, and one that the cut can hold lands; or an
    /// acknowledged invalidation below that tenure covers every publication
    /// that the cut can hold, and every later publication carries the
    /// witness or is covered as well, so the restore stands on nothing that
    /// a load can hold. A restore of the entry fails as a live-only entry's
    /// does, whatever the rows of its key name.
    NoRestore,
}

/// Whether `row` records that its label expired: the expiry, or the
/// visibility end it caused.
fn records_expiry(row: &Row) -> bool {
    row.kind == ActionKind::Expire
        || (row.kind == ActionKind::VisibilityEnded && row.cause == Some(VisibilityCause::Expiry))
}

/// Whether a restore of `entry`'s key and label recorded in `tenure` makes
/// the label resident again between `removal` and `bound` in every legal
/// order: [`precedes`] orders `removal` before the restore and the restore
/// before `bound`.
fn resupplied(
    live: &[&Row],
    log: &ActivationLog,
    entry: &Row,
    (removal, bound): (&Row, &Row),
    tenure: Tenure,
) -> bool {
    live.iter().any(|restore| {
        restore.kind == ActionKind::Restore
            && restore.records_event()
            && restore.key() == entry.key()
            && restore.label == entry.label
            && log.tag(restore) == tenure
            && precedes(live, removal, restore, tenure, log)
            && precedes(live, restore, bound, tenure, log)
    })
}

/// Whether `row`, a recorded row of captured `entry`'s key and label, ended
/// the entry's residence behind the capture. An expiry, an eviction and the
/// visibility end of either do. A visibility end by collision collateral or
/// by the end of a grace is a notice: it selects a resident label or reports
/// what took the label out before it. Where that was recorded in its tenure
/// ahead of the capture, with no restore between ([`resupplied`]), the notice
/// ends nothing behind the capture.
fn ends_residence(rows: &[&Row], log: &ActivationLog, entry: &Row, row: &Row) -> bool {
    let ends = |row: &Row| {
        matches!(
            row.kind,
            ActionKind::Expire | ActionKind::Evict | ActionKind::VisibilityEnded
        )
    };
    let tenure = log.tag(row);
    let reports = |ahead: &Row| {
        ends(ahead)
            && names_label(ahead, entry.key(), entry.label)
            && log.tag(ahead) == tenure
            && ahead.responded < entry.responded
            && !resupplied(rows, log, entry, (ahead, row), tenure)
    };
    records_expiry(row)
        || row.is_logical_eviction()
        || (ends(row) && !rows.iter().any(|ahead| reports(ahead)))
}

/// The rows whose effect may remove captured `entry` from the retained set
/// of `activation` when `published` is the publication its cut captured, or
/// `entry` itself where no publication its cut can hold lands: each by its
/// place in `rows`, with the segment a publication of another label or an
/// invalidation takes hold in, and no segment for a recorded row that ended
/// its residence ([`ends_residence`]) and that no later restore undid
/// ([`undone`]). A caller that forces the landing of
/// `published` passes the rows in which it landed ([`landing`]); no landing
/// is forced here. `whole` holds the rows of the history as they stand, and
/// `whatever` says how a restore behind an end is read ([`undone`]).
///
/// An invalidation of the activated tenure removes nothing where that tenure
/// restores the entry: ahead of the restore it would leave the restore a
/// covered version, which no legal order holds.
fn removals(
    (rows, whole): (&[&Row], &[&Row]),
    whatever: bool,
    log: &ActivationLog,
    activation: &Activation,
    entry: &Row,
    published: &Row,
) -> Vec<(usize, Option<Tenure>)> {
    let tenure = activation.tenure;
    let (key, label) = (entry.key(), entry.label);
    let restored = rows.iter().any(|row| {
        row.kind == ActionKind::Restore
            && row.records_event()
            && log.tag(row) == tenure
            && row.key() == key
            && row.label == label
    });
    let mut removals = Vec::new();
    for (at, &row) in rows.iter().enumerate() {
        if row.key() != key {
            continue;
        }
        match row.kind {
            ActionKind::Publish | ActionKind::Replace if row.label != label => {
                let landing = segments(rows, row, log).filter(|&(low, _)| low < tenure);
                if let Some((_, segment)) = landing
                    && after_in(rows, row, published, segment, log)
                {
                    removals.push((at, Some(segment)));
                }
            }
            ActionKind::Invalidate => {
                let mut landings = invalidated(rows, row, published, tenure, None, log);
                landings.retain(|&segment| segment < tenure || !restored);
                removals.extend(landings.into_iter().map(|segment| (at, Some(segment))));
            }
            _ => {
                let removes = ended_below(rows, log, activation, entry, row)
                    && !undone((rows, whole), whatever, log, activation, entry, row);
                removals.extend(removes.then_some((at, None)));
            }
        }
    }
    removals
}

/// Whether a recorded restore of captured `entry`'s label undid `end`, a
/// recorded end of it, below `activation`'s tenure. The restore stands
/// behind the end: in a later tenure, or behind its response in the end's
/// own. What it undoes turns on the kind of end:
///
/// - An expiry, or the visibility end of one, no restore undoes: the
///   deadline stays passed, and a later load may leave the entry out.
/// - An eviction, the visibility end of one, the end of a grace or
///   collision collateral, a restore undoes unless it may have brought
///   another publication of the label. That is one that the entry's cut
///   cannot hold, without the witness, of a tenure below the restoring
///   one, acknowledged or pending in `whole`, where a publication that a
///   reading refused keeps its outcome, and with a sample that fits. Where
///   one stands, the end counts. With `whatever`, the restore undoes the
///   end whatever it may have brought, and a restore of the end's own
///   tenure that overlaps the end undoes it as well
///   ([`judge_retention`]).
fn undone(
    (rows, whole): (&[&Row], &[&Row]),
    whatever: bool,
    log: &ActivationLog,
    activation: &Activation,
    entry: &Row,
    end: &Row,
) -> bool {
    if records_expiry(end) {
        return false;
    }
    let ended = log.tag(end);
    let behind = |restore: &Row| {
        let by = log.tag(restore);
        let (opened, closed) = restore.interval();
        let across = whatever && end.interval().0 <= closed;
        ended < by || (ended == by && (end.interval().1 < opened || across))
    };
    let brought = |restore: &Row| {
        !whatever
            && (publications(whole, log, entry).into_iter()).any(|(row, segment)| {
                row.provider.is_none()
                    && segment < log.tag(restore)
                    && sampled_in(whole, log, row, segment)
                    && !(segment <= log.tag(entry) && row.invoked < entry.responded)
            })
    };
    rows.iter().any(|restore| {
        restore.kind == ActionKind::Restore
            && restore.records_event()
            && restore.key() == entry.key()
            && restore.label == entry.label
            && log.tag(restore) < activation.tenure
            && behind(restore)
            && !brought(restore)
    })
}

/// Whether `row`, a recorded row of captured `entry`'s key and label, ended
/// the entry's residence below `activation`'s tenure: behind the capture
/// and ahead of the activation ([`ends_residence`]). A row of an earlier
/// tenure than the capture's stands ahead of the capture, though its
/// response stands behind the capture's.
fn ended_below(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    entry: &Row,
    row: &Row,
) -> bool {
    row.key() == entry.key()
        && row.label == entry.label
        && row.records_event()
        && log.tag(entry) <= log.tag(row)
        && log.tag(row) < activation.tenure
        && entry.responded < row.responded
        && row.responded < Some(activation.at)
        && ends_residence(rows, log, entry, row)
}

/// How the member that a cut captured reads its key's history ([`reading`]).
struct Reading<'r> {
    /// The publications of the label that the cut can hold ([`held`]), each
    /// with the segment it may take hold in.
    candidates: Vec<(&'r Row, Tenure)>,
    /// The rows that stand as another copy ([`copied`]).
    copies: Vec<(&'r Row, Row)>,
    /// The publications of the label that the cut cannot hold, each with
    /// the segment it may take hold in.
    again: Vec<(&'r Row, Tenure)>,
}

impl Reading<'_> {
    /// Whether an acknowledged publication of the label is none that the
    /// cut can hold.
    fn republished(&self) -> bool {
        let acknowledged = |row: &Row| row.outcome == Some(Outcome::Acknowledged);
        self.again.iter().any(|&(row, _)| acknowledged(row))
    }

    /// Whether every publication of the label that takes hold below
    /// `tenure` carries the witness.
    fn witnessed_alone(&self, tenure: Tenure) -> bool {
        let below = self.again.iter().filter(|&&(_, segment)| segment < tenure);
        (self.candidates.iter().chain(below)).all(|(row, _)| row.provider.is_some())
    }

    /// Whether the reading holds a row as another copy that the rows as
    /// they stand hold to more: a use that records nothing, or an
    /// acknowledged publication refused. A cancelled or timed-out
    /// publication that it refuses can be refused in the rows as they stand
    /// as well, so each order of such a reading is an order of those rows,
    /// but for the clock sample that the refused copy of an attempt whose
    /// tenure was open leaves off ([`refused`]).
    fn rereads(&self) -> bool {
        self.copies.iter().any(|(row, _)| {
            !(matches!(row.kind, ActionKind::Publish | ActionKind::Replace) && row.pending_effect())
        })
    }
}

/// `live` as the member that a cut captured as `entry` reads it.
///
/// A label publishes once in the key model. A publication of the label that
/// the cut cannot hold ([`held`]) is therefore refused, and a use that an
/// acknowledged one explains is no use of the member: its row keeps its
/// place and its clock sample and records nothing. The publications of
/// `later` explain uses in the same way ([`Capture::later`]). A restore names
/// its cut and stays the member's here; [`Capture::readings`] sets aside
/// a later tenure's restore behind such a publication.
fn reading<'r>(live: &[&'r Row], log: &ActivationLog, entry: &Row, later: &[&Row]) -> Reading<'r> {
    let holds = |row: &Row, segment| held(live, log, entry, row, segment);
    let (republished, rest): (Vec<&Row>, Vec<&Row>) = live.iter().copied().partition(|row| {
        matches!(row.kind, ActionKind::Publish | ActionKind::Replace)
            && row.key() == entry.key()
            && row.label == entry.label
            && row.outcome == Some(Outcome::Acknowledged)
            && !holds(row, log.domain(row))
    });
    let (candidates, attempts): (Vec<_>, Vec<_>) = (publications(&rest, log, entry).into_iter())
        .partition(|&(row, segment)| holds(row, segment));
    let republished: Vec<_> = (republished.into_iter())
        .map(|row| (row, log.domain(row)))
        .collect();
    let explains = |used: &Row| {
        let above = (attempts.iter())
            .filter(|&&(row, _)| later.iter().any(|&known| std::ptr::eq(known, row)));
        republished.iter().chain(above).any(|&(row, segment)| {
            segment < log.tag(used)
                || (segment == log.tag(used) && row.interval().0 < used.interval().1)
        })
    };
    let explained = live.iter().copied().filter(|used| {
        used.kind != ActionKind::Restore
            && names_label(used, entry.key(), entry.label)
            && explains(used)
    });
    let explained = explained.map(|used| (used, unrecorded(used)));
    let refused = (republished.iter().chain(&attempts))
        .map(|&(row, segment)| (row, refused(log, row, segment)));
    // An attempt whose own sample fits no clock lands nowhere.
    let fits = |&&(row, segment): &&(&Row, Tenure)| sampled_in(live, log, row, segment);
    Reading {
        copies: refused.chain(explained).collect(),
        again: (republished.iter())
            .chain(attempts.iter().filter(fits))
            .copied()
            .collect(),
        candidates,
    }
}

/// One effect whose landing beside a candidate the key search decides
/// ([`Capture::effects`]).
struct Effect {
    /// Its place in the rows of [`Capture::live`].
    at: usize,
    /// The segment it takes hold in.
    segment: Tenure,
    /// Whether it removes the entry wherever it lands in that segment. One
    /// that does not removes the entry only behind the candidate.
    anywhere: bool,
    /// Whether the reading lands it with no search: a cancelled or
    /// timed-out invalidation behind the candidate that nothing opposes
    /// there. The rows as they stand are still asked ([`Capture::stands`]).
    unopposed: bool,
}

/// One captured entry at an activation, with the rows its class is read on
/// ([`owed`]).
struct Capture<'r> {
    /// The live rows that name the candidates and the effects, and the
    /// visibility ends that slot releases imply.
    live: &'r [&'r Row],
    /// The rows of the whole history, which the key search orders. They are
    /// `live`, but for a reduced view ([`excluded_by_unknown`]), whose rows
    /// left out still explain others.
    whole: &'r [&'r Row],
    log: &'r ActivationLog,
    activation: &'r Activation,
    /// The entries that the activation's cut captured before it.
    captured: &'r [&'r Row],
    /// Every capture that the history records, by that cut or another.
    every: &'r [&'r Row],
    /// The first restore of each tenure that activated from a cut
    /// ([`first_restores`]).
    firsts: &'r [(Tenure, Option<Ordinal>)],
    entry: &'r Row,
    /// Whether an eviction that can be a recovery's refusal
    /// ([`Capture::refusal`]) is read as one, and set aside beside a
    /// publication that explains it ([`Capture::readings`]). [`owed`]
    /// reads the entry both ways.
    aside: bool,
    /// Whether a restore behind an end undoes it whatever it may have
    /// brought ([`undone`]), as one reading of [`judge_retention`] has it.
    whatever: bool,
}

/// Every capture that `rows` record, by any cut.
fn captures<'r>(rows: &[&'r Row]) -> Vec<&'r Row> {
    let recorded = |row: &&Row| row.kind == ActionKind::Captured && row.records_event();
    rows.iter().copied().filter(recorded).collect()
}

/// The first restore ([`first_restore`]) of each tenure that activated from
/// a cut, read on `rows` with their recovery evidence: a mark of a first
/// restore is such a row, and the live rows hold none.
fn first_restores(rows: &[&Row], log: &ActivationLog) -> Vec<(Tenure, Option<Ordinal>)> {
    (log.activations().iter())
        .filter(|by| by.cut.is_some())
        .map(|by| (by.tenure, first_restore(rows, log, by)))
        .collect()
}

/// Whether the cut that captured `entries` can hold ([`held`]) a witnessed
/// publication of a label that it captured for `key`.
fn holds_witness(live: &[&Row], log: &ActivationLog, entries: &[&Row], key: Option<KeyId>) -> bool {
    let of_key = entries.iter().filter(|entry| entry.key() == key);
    of_key.filter(|entry| entry.label.is_some()).any(|entry| {
        let candidates = reading(live, log, entry, &[]).candidates;
        candidates.iter().any(|(row, _)| row.provider.is_some())
    })
}

/// Whether invalidation `row`, taking effect in `segment`, covers
/// `published` in every legal order: by its versions or, with none, from a
/// segment above the publication's or behind the publication in its own
/// ([`precedes`]).
fn covers_for_certain(
    rows: &[&Row],
    row: &Row,
    published: &Row,
    segment: Tenure,
    log: &ActivationLog,
) -> bool {
    match row.covers {
        Some(cover) => cover.contains(published.version),
        None => {
            let publishing =
                segments(rows, published, log).map_or(log.domain(published), |(low, _)| low);
            segment > publishing
                || (segment == publishing && precedes(rows, published, row, segment, log))
        }
    }
}

/// Whether `published` is covered for certain below `tenure`: an
/// acknowledged invalidation of its key covers it in a landing below the
/// tenure ([`invalidated`]), in every legal order ([`covers_for_certain`]).
fn covered_below(live: &[&Row], log: &ActivationLog, tenure: Tenure, published: &Row) -> bool {
    live.iter().any(|row| {
        row.kind == ActionKind::Invalidate
            && row.key() == published.key()
            && row.outcome == Some(Outcome::Acknowledged)
            && (invalidated(live, row, published, tenure, None, log).iter())
                .any(|&at| at < tenure && covers_for_certain(live, row, published, at, log))
    })
}

/// What [`unsupplied_use`] says of a captured entry whose label the
/// activated tenure names and restores nowhere from the cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unsupplied {
    /// The tenure reads the label, by a hit or an expired lookup, or
    /// records its expiry, and no load holds what alone explains that.
    Read,
    /// Visibility ends, or evictions behind the tenure's first restore,
    /// alone name the label, and no load holds what alone explains them.
    Ended,
    /// A cancelled or timed-out publication without the witness behind the
    /// capture could supply the row, and no row shows that a load brought
    /// it.
    Disputed,
}

/// Whether a row of `activation`'s tenure shows captured `entry` held
/// though nothing that a load is shown to hold supplies it. The tenure
/// restores the label nowhere from the cut. A row that an
/// acknowledged publication of the label supplies is no such row: one of
/// the activated tenure invoked ahead of the row's response, or one
/// without the witness of a tenure between the capture's and the activated
/// one. A cancelled or timed-out publication that lands alone
/// ([`lands_alone`]) supplies a row in the same places; a search that
/// stops without an answer counts as no supply.
///
/// A publication of the label with the witness, whose sample fits, stands
/// behind the capture in the capture's own tenure, and no load holds it.
/// None without the witness stands there that an acknowledged invalidation
/// leaves uncovered ([`covered_below`]), which the certified suffix could
/// hold. [`Unsupplied::Read`] where the tenure reads the label, by a hit
/// or an expired lookup, or records its expiry. [`Unsupplied::Ended`]
/// where visibility ends alone name it there, or evictions
/// whose interval starts behind `first`, the tenure's first restore from the cut: an end
/// can report an earlier removal, and an eviction ahead of that restore is
/// the recovery's refusal and shows nothing held. So what excuses the
/// missing restore, damage or an effect that removed the entry, supplies
/// no use.
///
/// [`Unsupplied::Disputed`] where a cancelled or timed-out publication
/// without the witness stands there that no acknowledged invalidation
/// covers for certain, and no acknowledged one without the witness. The
/// certified suffix can hold it, and nothing in the rows shows that a load
/// brought it, so behind what excuses the missing restore the key is
/// undecided.
fn unsupplied_use(
    live: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    entry: &Row,
    first: Option<Ordinal>,
    search: KeySearch<'_>,
) -> Option<Unsupplied> {
    let named = |row: &&&Row| {
        log.tag(row) == activation.tenure && names_label(row, entry.key(), entry.label)
    };
    let named: Vec<&&Row> = live.iter().filter(named).collect();
    let restores = |row: &&&Row| row.kind == ActionKind::Restore && row.cut == activation.cut;
    // An acknowledged publication of the label supplies a row, and so does
    // a cancelled or timed-out one that lands alone: one of the activated
    // tenure invoked ahead of the row's response, or one without the
    // witness of a tenure between the capture's and the activated one.
    let own = log.tag(entry);
    let mut supplied = |used: &Row| {
        live.iter().any(|row| {
            let at = log.domain(row);
            matches!(row.kind, ActionKind::Publish | ActionKind::Replace)
                && row.key() == entry.key()
                && row.label == entry.label
                && ((at == activation.tenure && row.interval().0 < used.interval().1)
                    || (row.provider.is_none() && own < at && at < activation.tenure))
                && (row.outcome == Some(Outcome::Acknowledged)
                    || (row.pending_effect()
                        && lands_alone(live, log, row, &mut *search).unwrap_or(false)))
        })
    };
    let used: Vec<&&Row> = (named.iter().copied())
        .filter(|row| !supplied(row))
        .collect();
    let of = |kinds: [ActionKind; 2]| used.iter().any(|row| kinds.contains(&row.kind));
    let reads = of([ActionKind::Lookup, ActionKind::Expire]);
    let evicted = |row: &&&Row| {
        row.kind == ActionKind::Evict && first.is_some_and(|first| row.interval().0 > first.0)
    };
    let ends = of([ActionKind::VisibilityEnded; 2]) || used.iter().any(evicted);
    let behind: Vec<&Row> = (reading(live, log, entry, &[]).again.iter())
        .filter(|&&(_, segment)| segment == own)
        .map(|&(row, _)| row)
        .collect();
    let witnessed = behind.iter().any(|row| row.provider.is_some());
    let plain = |pending: bool| {
        behind.iter().any(|row| {
            row.provider.is_none()
                && row.pending_effect() == pending
                && !covered_below(live, log, activation.tenure, row)
        })
    };
    if !(reads || ends) || named.iter().any(restores) {
        return None;
    }
    match (witnessed, plain(false), plain(true)) {
        (true, false, false) if reads => Some(Unsupplied::Read),
        (true, false, false) => Some(Unsupplied::Ended),
        (_, false, true) => Some(Unsupplied::Disputed),
        _ => None,
    }
}

impl<'r> Capture<'r> {
    /// Whether `row` is an eviction of the label that can be a recovery's
    /// refusal: by the activated tenure or a later one that activated from
    /// a cut, with its interval starting ahead of its tenure's first
    /// restore from its cut, or where that tenure restores nothing.
    fn refusal(&self, row: &Row) -> bool {
        let (log, entry) = (self.log, self.entry);
        row.kind == ActionKind::Evict
            && names_label(row, entry.key(), entry.label)
            && self.firsts.iter().any(|&(by, first)| {
                by >= self.activation.tenure
                    && by == log.tag(row)
                    && first.is_none_or(|first| row.interval().0 < first.0)
            })
    }

    /// Whether `row` ended the label below the activated tenure, behind the
    /// capture and ahead of the activation ([`ended_below`]), as `rows`
    /// record it. It ended the label whichever publication it selected.
    fn ended_below(&self, rows: &[&Row], row: &Row) -> bool {
        ended_below(rows, self.log, self.activation, self.entry, row)
    }

    /// Whether some legal order of the whole history as it stands lands
    /// invalidation `effect` as `placed`, the copy with which a reading
    /// landed it where it removes the entry: no row is
    /// set aside, no publication refused, and every use recorded, but for
    /// a use of the entry's label that can stand ahead of the landing.
    /// Such a use says nothing against a landing behind it;
    /// recorded, it would tie the label to one publication and refuse
    /// every other attempt at the label, which lands once. An
    /// invalidation that a reading lands excuses an omission only where
    /// this holds: the reading has taken out uses that can rule the landing
    /// out, and the key search knows each of them.
    ///
    /// A use that ended ahead of the invalidation's invocation stands
    /// ahead of every landing, and so does a use of a tenure below the
    /// landing's segment. A use of that segment whose interval overlaps
    /// the invalidation's stands ahead of a landing that comes behind it.
    /// So where the first question finds no order it is asked once more
    /// at each place inside the window that can part the two, from the
    /// earliest such use's start on: each such use that starts at or
    /// ahead of the place is left out, its copy ends at the place, and the
    /// landing is bound behind the place. The key search then says
    /// whether the use can stand there, by real time and by the clock. The
    /// places are the last one ahead of each row's end and of each such
    /// use's start, and the last one of the window: between two of them
    /// the later place binds the copies less and the landing alike. A use
    /// of a tenure above the landing's segment stands ahead of no landing
    /// there and stays recorded.
    ///
    /// The rows as they stand are ordered with no capture row, so an
    /// attempt behind the capture can land there in the captured
    /// version's place.
    ///
    /// It is asked where the reading rereads a row
    /// ([`Reading::rereads`]). A cancelled or timed-out publication may be
    /// refused in any order, so a reading that only refuses such
    /// publications orders the rows as they stand, and its answer holds,
    /// but for a clock sample that a refused copy leaves off.
    fn stands(
        &self,
        effect: &Row,
        placed: Row,
        search: KeySearch<'_>,
    ) -> Result<bool, Inconclusive> {
        let (log, entry) = (self.log, self.entry);
        let used = |row: &&Row| names_label(row, entry.key(), entry.label);
        let earlier = |used: &Row| {
            used.interval().1 < effect.interval().0 || Some(log.tag(used)) < placed.tenure
        };
        let (from, until) = placed.interval();
        let overlaps = |used: &Row| {
            !earlier(used) && used.interval().0 < until && Some(log.tag(used)) == placed.tenure
        };
        let starts = (self.whole.iter().copied().filter(used))
            .filter(|used| overlaps(used))
            .map(|used| used.interval().0);
        let mut places = std::collections::BTreeSet::new();
        if let Some(first) = starts.clone().min() {
            let last = until - 1;
            let ends = self.whole.iter().map(|row| row.interval().1);
            let parts = ends
                .chain(starts)
                .filter(|&part| first < part && part <= last);
            places.extend(
                parts
                    .map(|part| part - 1)
                    .chain((first <= last).then_some(last)),
            );
        }
        let asked = std::iter::once(None).chain(places.into_iter().map(Some));
        any_held(asked.map(|place| {
            let ahead = |used: &Row| {
                earlier(used)
                    || place.is_some_and(|place| overlaps(used) && used.interval().0 <= place)
            };
            let ahead: Vec<(&Row, Row)> = (self.whole.iter().copied().filter(used))
                .filter(|used| ahead(used))
                .map(|used| {
                    let mut copy = unrecorded(used);
                    if let Some(place) = place.filter(|_| overlaps(used)) {
                        copy.responded = Some(Ordinal(place.min(used.interval().1)));
                    }
                    (used, copy)
                })
                .collect();
            let mut placed = placed.clone();
            if let Some(place) = place {
                placed.invoked = Some(Ordinal(from.max(place + 1)));
            }
            copied(self.whole, &ahead, |rows| {
                lands_together(rows, log, &[(effect, placed)], &mut *search)
            })
        }))
    }

    /// The entry's [`reading`] of `live` and of `whole`, with two kinds
    /// of row set aside and one kept.
    ///
    /// Where the capture reads an eviction as a refusal (`aside`), an
    /// eviction of the label that can be one ([`Capture::refusal`])
    /// records nothing beside a publication of the
    /// label that the cut cannot hold and that can
    /// explain it: one that stands ahead of the eviction, with the witness
    /// or without it, and that no acknowledged invalidation covers for
    /// certain ([`covered_below`]). That publication explains the eviction,
    /// so the entry's candidates are asked without it.
    ///
    /// A recorded end of the label below the activated tenure, behind the
    /// capture and ahead of the activation, stays recorded whoever explains
    /// it ([`ended_below`]): it ended the label.
    ///
    /// A restore of the label by a later tenure records nothing either
    /// where a publication of `later` stands below that tenure, or ahead of
    /// the restore in it: the restore is that publication's, whichever cut
    /// it names.
    fn readings(&self, later: &[&Row]) -> (Reading<'r>, Reading<'r>) {
        let (log, entry, tenure) = (self.log, self.entry, self.activation.tenure);
        let read = |rows: &'r [&'r Row]| {
            let mut reading = reading(rows, log, entry, later);
            reading
                .copies
                .retain(|&(row, _)| !self.ended_below(rows, row));
            let explained = |evict: &&&Row| {
                let at = log.tag(evict);
                reading.again.iter().any(|&(published, segment)| {
                    (segment < at || (segment == at && published.interval().0 < evict.interval().1))
                        && !covered_below(rows, log, tenure, published)
                })
            };
            let refusals: Vec<&Row> = (rows.iter())
                .filter(|row| self.aside && self.refusal(row))
                .filter(explained)
                .copied()
                .collect();
            (reading.copies).extend(refusals.into_iter().map(|row| (row, unrecorded(row))));
            // A restore by a later tenure behind a publication of `later`.
            let supplies: Vec<(&Row, Tenure)> = (reading.again.iter().copied())
                .filter(|&(row, _)| later.iter().any(|&known| std::ptr::eq(known, row)))
                .collect();
            let recaptured = |restore: &&&Row| {
                let at = log.tag(restore);
                restore.kind == ActionKind::Restore
                    && names_label(restore, entry.key(), entry.label)
                    && at > tenure
                    && supplies.iter().any(|&(known, segment)| {
                        segment < at || (segment == at && known.interval().0 < restore.interval().1)
                    })
            };
            let recaptured = rows.iter().filter(recaptured);
            (reading.copies).extend(recaptured.map(|&row| (row, unrecorded(row))));
            reading
        };
        (read(self.live), read(self.whole))
    }

    /// Whether an acknowledged invalidation with no version stands behind
    /// the capture and below the activated tenure: it takes out whatever
    /// the cut captured.
    fn taken(&self) -> bool {
        let (log, entry) = (self.log, self.entry);
        self.whole.iter().any(|row| {
            row.kind == ActionKind::Invalidate
                && row.key() == entry.key()
                && row.covers.is_none()
                && row.outcome == Some(Outcome::Acknowledged)
                && entry.interval().1 < row.interval().0
                && log.tag(row) < self.activation.tenure
        })
    }

    /// Whether the cut can hold a witnessed publication of a label that it
    /// captured for the entry's key ([`holds_witness`]), in the whole
    /// history: a row that a reduced view leaves out makes no decided key
    /// undecided there.
    fn witness(&self) -> bool {
        holds_witness(self.whole, self.log, self.captured, self.entry.key())
    }

    /// The cancelled or timed-out publications of the entry's label that
    /// take hold above the tenure of the capture, where they explain uses
    /// that `own`, the reading without them, leaves to the member.
    fn above(&self, own: &Reading<'_>) -> Vec<&'r Row> {
        let above: Vec<&Row> = publications(self.whole, self.log, self.entry)
            .into_iter()
            .filter(|&(row, segment)| row.pending_effect() && segment > self.log.tag(self.entry))
            .map(|(row, _)| row)
            .collect();
        let read = self.readings(&above).1;
        if read.copies.len() > own.copies.len() {
            above
        } else {
            Vec::new()
        }
    }

    /// Whether a cancelled or timed-out publication of the entry's label
    /// that the cut cannot hold, and whose sample fits ([`sampled_in`]),
    /// stands where it could explain a row of the label: in a tenure below
    /// that row's, or invoked ahead of its response. With `used`, the row
    /// is a use and no restore, and the activated tenure restores the label
    /// or the publication stands below that tenure.
    fn again(&self, used: bool) -> bool {
        let (live, log, entry) = (self.whole, self.log, self.entry);
        let tenure = self.activation.tenure;
        let named = |row: &&&Row| names_label(row, entry.key(), entry.label);
        let restore = |row: &Row| row.kind == ActionKind::Restore;
        let restored =
            (live.iter().filter(named)).any(|row| restore(row) && log.tag(row) == tenure);
        let again: Vec<(&Row, Tenure)> = (publications(live, log, entry).into_iter())
            .filter(|&(row, segment)| {
                row.pending_effect()
                    && sampled_in(live, log, row, segment)
                    && !held(live, log, entry, row, segment)
                    && (!used || restored || segment < tenure)
            })
            .collect();
        live.iter().filter(named).any(|row| {
            let at = log.tag(row);
            !(used && restore(row))
                && again.iter().any(|&(published, segment)| {
                    segment < at || (segment == at && published.interval().0 < row.interval().1)
                })
        })
    }

    /// Whether a row of the label in the activated tenure stands on no
    /// publication that the cut can hold, beside one that it cannot.
    ///
    /// The row is a restore from the activated cut with a publication of
    /// `ordered`'s ([`Reading::again`]) invoked ahead of its response, or a
    /// use with a witnessed one between the capture's tenure and the
    /// activated one, which [`Capture::later`] would let explain it and no
    /// recovery can load. A publication without the witness in the capture's
    /// own tenure is no rival of a restore: a recovery can hold it by the
    /// certified suffix. A cancelled or timed-out one is a rival all the
    /// same, of a restore and of a use, where it was invoked ahead of the
    /// response of an acknowledged invalidation that takes a candidate out
    /// and no acknowledged invalidation covers it for certain: the label
    /// stood when it was made, so by one reading it could only be refused.
    /// So is such a one of a tenure between, of a use. The row stands on
    /// nothing where no candidate lands
    /// in the rows at or below the activated tenure. That tenure's own
    /// invalidations of the key are left out of those rows where every such
    /// publication is the tenure's own: what it takes out beside its own
    /// publication is its own. An acknowledged one whose response stands
    /// ahead of the tenure's restore of the label from the cut stays among
    /// them: the tenure took the entry out and then restored it, and its
    /// own publication supplies no restore from the cut. Where the capture
    /// names no publication of
    /// the history, the row stands on nothing behind an acknowledged
    /// invalidation with no version, behind the capture and below the
    /// activated tenure, which takes out whatever the cut captured.
    fn unfounded(
        &self,
        ordered: &Reading<'_>,
        search: KeySearch<'_>,
    ) -> Result<bool, Inconclusive> {
        let (log, entry) = (self.log, self.entry);
        let (tenure, key, own) = (self.activation.tenure, entry.key(), log.tag(entry));
        let invalidates = |row: &Row| row.kind == ActionKind::Invalidate && row.key() == key;
        // A cancelled or timed-out publication without the witness that was
        // invoked ahead of the response of an acknowledged invalidation
        // that takes a candidate out, and that no acknowledged invalidation
        // covers for certain: the label stood when it was made, so by one
        // reading it could only be refused.
        let disputed = |published: &Row| {
            published.provider.is_none()
                && published.pending_effect()
                && !covered_below(self.whole, log, tenure, published)
                && self.whole.iter().any(|row| {
                    invalidates(row)
                        && row.outcome == Some(Outcome::Acknowledged)
                        && published.interval().0 < row.interval().1
                        && (ordered.candidates.iter()).any(|&(held, _)| match row.covers {
                            Some(cover) => cover.contains(held.version),
                            None => after_in(self.whole, row, held, log.domain(row), log),
                        })
                })
        };
        let later: Vec<(&Row, Tenure)> = (ordered.again.iter().copied())
            .filter(|&(row, segment)| row.provider.is_some() || segment != own || disputed(row))
            .collect();
        if later.is_empty() {
            return Ok(false);
        }
        let named = |row: &&&Row| log.tag(row) == tenure && names_label(row, key, entry.label);
        let restores =
            |row: &Row| row.kind == ActionKind::Restore && row.cut == self.activation.cut;
        let counts = |row: &Row, published: &Row, segment: Tenure| {
            if restores(row) {
                segment < tenure || (segment == tenure && published.interval().0 < row.interval().1)
            } else {
                (published.provider.is_some() && own < segment && segment < tenure)
                    || (segment < tenure && disputed(published))
            }
        };
        let rivals: Vec<Tenure> = (self.whole.iter().filter(named))
            .flat_map(|row| {
                let rival =
                    move |&&(published, segment): &&(&Row, Tenure)| counts(row, published, segment);
                later.iter().filter(rival).map(|&(_, segment)| segment)
            })
            .collect();
        if rivals.is_empty() {
            return Ok(false);
        }
        if ordered.candidates.is_empty() {
            return Ok(self.taken());
        }
        // What the activated tenure takes out is its own, but beside a
        // rival below that tenure, which no row of the tenure explains,
        // and but for an acknowledged invalidation ahead of its restore
        // from the cut: it took the entry out and then restored it.
        let own_covers = rivals.iter().any(|&segment| segment < tenure);
        let ahead = |row: &Row| {
            row.outcome == Some(Outcome::Acknowledged)
                && (self.whole.iter().filter(named))
                    .any(|restore| restores(restore) && row.interval().1 < restore.interval().0)
        };
        let tags: Vec<Tenure> = self.whole.iter().map(|row| log.tag(row)).collect();
        let lands = copied(self.whole, &ordered.copies, |rows| {
            let below: Vec<&Row> = (rows.iter().copied().zip(&tags))
                .filter(|&(row, at)| match at.cmp(&tenure) {
                    std::cmp::Ordering::Less => true,
                    std::cmp::Ordering::Equal => own_covers || !invalidates(row) || ahead(row),
                    std::cmp::Ordering::Greater => false,
                })
                .map(|(row, _)| row)
                .collect();
            any_held(
                ordered
                    .candidates
                    .iter()
                    .map(|&(published, _)| lands_alone(&below, log, published, &mut *search)),
            )
        })?;
        Ok(!lands)
    }

    /// Whether two activations may read the entry's key in two ways: a
    /// tenure below the activated one that activated from a cut has a row
    /// that restores, uses or ends a captured label of the key, something
    /// of the key is open, and a cut can hold a witnessed publication of a
    /// label that it captured for the key ([`holds_witness`]). For this
    /// question a label is captured where any cut of the history captured
    /// it: each takeover makes a cut of its own, which need not hold what
    /// the one before it held. Open is a cancelled or timed-out
    /// invalidation of the key, or such a publication. The one publication
    /// of a captured label is not open: its capture shows that it landed.
    /// With nothing open two activations read the key one way.
    fn used_below(&self) -> bool {
        let (log, key) = (self.log, self.entry.key());
        let below = |at: Tenure| {
            (log.activations().iter()).any(|other| other.cut.is_some() && other.tenure == at)
                && at < self.activation.tenure
        };
        let captures: Vec<&Row> = (self.every.iter().copied())
            .filter(|row| row.key() == key && row.label.is_some())
            .collect();
        let captured =
            |row: &Row| (captures.iter()).any(|entry| names_label(row, key, entry.label));
        let published = |row: &&&Row| {
            matches!(row.kind, ActionKind::Publish | ActionKind::Replace) && row.key() == key
        };
        let landed = |row: &Row| {
            let label = |other: &&&Row| other.label == row.label;
            (captures.iter()).any(|entry| entry.label == row.label)
                && self.whole.iter().filter(published).filter(label).count() == 1
        };
        let open = (self.whole.iter()).any(|row| {
            row.pending_effect()
                && row.key() == key
                && (row.kind == ActionKind::Invalidate || !landed(row))
        });
        open && (self.whole.iter()).any(|row| below(log.tag(row)) && captured(row))
            && holds_witness(self.whole, log, &captures, key)
    }

    /// Each of `above` ([`Capture::above`]) that lands alone in some legal
    /// order: one that lands in none explains nothing.
    fn later(
        &self,
        mut above: Vec<&'r Row>,
        search: KeySearch<'_>,
    ) -> Result<Vec<&'r Row>, Inconclusive> {
        let mut stopped = None;
        above.retain(|row| {
            lands_alone(self.whole, self.log, row, &mut *search).unwrap_or_else(|reason| {
                stopped = Some(reason);
                false
            })
        });
        stopped.map_or(Ok(above), Err)
    }

    /// Whether some legal order of the key's operations lands candidate
    /// `published` and refuses every other cancelled or timed-out
    /// publication of its label, as `ordered` reads `whole`.
    ///
    /// An acknowledged publication landed in every legal order of the key,
    /// and so did the one publication of a label that a row uses. Neither
    /// asks the search. A key with no legal order fails by itself, and a
    /// failure stays due where the key's own search stopped short of that.
    fn lands(
        &self,
        ordered: &Reading<'_>,
        published: &Row,
        search: KeySearch<'_>,
    ) -> Result<bool, Inconclusive> {
        if published.outcome == Some(Outcome::Acknowledged) {
            return Ok(true);
        }
        let (key, label) = (published.key(), published.label);
        let used = || (self.whole.iter()).any(|row| names_label(row, key, label));
        let alone = || {
            let known = publications(self.whole, self.log, published);
            matches!(known[..], [(row, _)] if std::ptr::eq(row, published))
        };
        if ordered.copies.is_empty() && used() && alone() {
            return Ok(true);
        }
        copied(self.whole, &ordered.copies, |rows| {
            lands_alone(rows, self.log, published, search)
        })
    }

    /// The effects that may remove the entry once candidate `published`
    /// landed ([`removals`]) and that only the key search can place beside
    /// it, as `seen` reads `live`. `None` where an effect removes the entry
    /// in every order that lands the candidate, or in one that no use of the
    /// key opposes.
    ///
    /// A recorded expiry, eviction or visibility end asks nothing. An effect
    /// removes the
    /// entry wherever it lands where it is an interval invalidation, whose
    /// cover of a version is permanent, or where every order places it
    /// behind the candidate. An acknowledged one of these landed. A
    /// cancelled or timed-out invalidation behind the candidate may have
    /// landed where nothing opposes it ([`unopposed`]); where `seen` reads a
    /// row as another copy ([`Reading::rereads`]), it is handed on, so that
    /// the rows as they stand
    /// are asked ([`Capture::removes`]). The search decides
    /// every other one, a cancelled or timed-out publication of another
    /// label among them: a use of that label can show that another attempt
    /// at it landed.
    fn effects(&self, seen: &Reading<'_>, published: &Row) -> Option<Vec<Effect>> {
        let effect = |rows: &[&Row], landed: &Row, (at, segment): (usize, Option<Tenure>)| {
            let segment = segment?;
            let effect = rows[at];
            let invalidation = effect.kind == ActionKind::Invalidate;
            let origin = self.log.tag(landed);
            let behind = segment > origin || precedes(rows, landed, effect, segment, self.log);
            let anywhere = behind || (invalidation && effect.covers.is_some());
            let pending = effect.pending_effect();
            let unopposed =
                pending && invalidation && behind && unopposed(rows, self.log, effect, segment);
            let certain = if pending {
                unopposed && !seen.rereads()
            } else {
                anywhere
            };
            (!certain).then_some(Effect {
                at,
                segment,
                anywhere,
                unopposed,
            })
        };
        copied(self.live, &seen.copies, |rows| {
            landing(rows, self.log, published, |rows, landed| {
                let removals = removals(
                    (rows, self.whole),
                    self.whatever,
                    self.log,
                    self.activation,
                    self.entry,
                    landed,
                );
                (removals
                    .into_iter()
                    .map(|removal| effect(rows, landed, removal)))
                .collect()
            })
        })
        .flatten()
    }

    /// Whether some legal order lands candidate `published` and lands
    /// `effect` where it removes the entry, as `ordered` reads `whole`. An
    /// invalidation that `ordered` lands beside rows
    /// that it rereads ([`Reading::rereads`]), cancelled, timed out or
    /// acknowledged, removes the entry only where
    /// the rows as they
    /// stand land it there too ([`Capture::stands`]).
    fn removes(
        &self,
        ordered: &Reading<'_>,
        published: &Row,
        effect: &Effect,
        search: KeySearch<'_>,
    ) -> Result<bool, Inconclusive> {
        let row = self.live[effect.at];
        let asked = row.kind == ActionKind::Invalidate && ordered.rereads();
        copied(self.whole, &ordered.copies, |rows| {
            let origin = landed(rows, self.log, published);
            let removal = taken_hold(rows, self.log, row, effect.segment);
            let Some((origin, removal)) = origin.zip(removal) else {
                return Ok(false);
            };
            let orders = if effect.anywhere {
                vec![(origin, removal)]
            } else {
                ahead_of(rows, self.log, &origin, &removal)
            };
            any_held(orders.into_iter().map(|(origin, removal)| {
                let placed = removal.clone();
                let copies = [(published, origin), (row, removal)];
                let lands =
                    effect.unopposed || lands_together(rows, self.log, &copies, &mut *search)?;
                if lands && asked {
                    self.stands(row, placed, &mut *search)
                } else {
                    Ok(lands)
                }
            }))
        })
    }

    /// Whether an effect may have removed the entry where no publication
    /// that its cut can hold lands. The capture then stands for the
    /// publication that did, at a version the history does not name.
    ///
    /// A label publishes once, so an attempt at it that takes hold in the
    /// tenure of the capture or below it explains no use. Beside a timed-out
    /// effect, a timed-out attempt of a later tenure explains none either:
    /// the use shows that the effect did not take hold. A use behind an
    /// acknowledged invalidation that covers the entry, above the tenure of
    /// the capture, is none of the entry's and shows nothing of it. An
    /// interval covers no entry of a version that the history does not name
    /// ([`Cover::contains`]). An acknowledged
    /// publication did land and explains a use. A timed-out effect counts
    /// where some legal order of the key lands it.
    ///
    /// The rows are read as `read` reads them, the capture's readings of
    /// `live` and of `whole`: a use or a restore that a
    /// reading sets aside records nothing here either. An invalidation
    /// with no version counts where it lands behind the capture alone, an
    /// acknowledged one whose window opens ahead of the capture among
    /// them, and beside a row set aside only where the rows as
    /// they stand land it there too ([`Capture::stands`]). Behind a named
    /// publication a landing ahead of the capture counts as well
    /// ([`removals`]).
    fn removed(
        &self,
        read: &(Reading<'r>, Reading<'r>),
        search: KeySearch<'_>,
    ) -> Result<bool, Inconclusive> {
        let (live, log, entry) = (self.live, self.log, self.entry);
        let aside = |reading: &Reading<'r>| -> Vec<(&'r Row, Row)> {
            let publication =
                |row: &Row| matches!(row.kind, ActionKind::Publish | ActionKind::Replace);
            (reading.copies.iter())
                .filter(|(row, _)| !publication(row))
                .cloned()
                .collect()
        };
        let behind_a_cover = |used: &Row| {
            let used_in = log.tag(used);
            live.iter().any(|&row| {
                let at = log.domain(row);
                row.kind == ActionKind::Invalidate
                    && row.outcome == Some(Outcome::Acknowledged)
                    && row.key() == entry.key()
                    && row.covers.unwrap_or(Cover::All).contains(entry.version)
                    && at > log.tag(entry)
                    && (at < used_in || (at == used_in && precedes(live, row, used, at, log)))
            })
        };
        let others = live.iter().copied().filter(|used| {
            used.kind != ActionKind::Restore
                && names_label(used, entry.key(), entry.label)
                && behind_a_cover(used)
        });
        let others: Vec<(&Row, Row)> = others
            .map(|used| (used, unrecorded(used)))
            .chain(aside(&read.0))
            .collect();
        let removing = |certain: bool| {
            let refuse = |published: &Row, segment: Tenure| {
                !sampled_in(live, log, published, segment)
                    || (published.pending_effect() && (!certain || segment <= log.tag(entry)))
            };
            let mut removals = copied(live, &others, |rows| {
                refusing(rows, log, entry, refuse, |rows| {
                    removals(
                        (rows, self.whole),
                        self.whatever,
                        log,
                        self.activation,
                        entry,
                        entry,
                    )
                })
            });
            removals.retain(|&(at, _)| certain != live[at].pending_effect());
            removals
        };
        let whole = aside(&read.1);
        // An invalidation with no version removes what the cut captured
        // only where it lands behind the capture.
        let from = entry.interval().1 + 1;
        let bound = |effect: &Row, segment: Tenure| {
            effect.kind == ActionKind::Invalidate
                && effect.covers.is_none()
                && segment == log.tag(entry)
                && effect.interval().0 < from
        };
        let placed = |effect: &Row, segment: Tenure, mut copy: Row| {
            let bound = bound(effect, segment);
            if bound {
                copy.invoked = Some(Ordinal(from));
            }
            (!bound || from <= copy.interval().1).then_some(copy)
        };
        // An acknowledged one whose window opens ahead of the capture did
        // land, and where it landed is asked as of a timed-out one.
        let open = |&(at, segment): &(usize, Option<Tenure>)| {
            segment.is_some_and(|segment| bound(live[at], segment))
        };
        let (asked, certain): (Vec<_>, Vec<_>) = removing(true).into_iter().partition(open);
        if !certain.is_empty() {
            return Ok(true);
        }
        any_held(
            asked
                .into_iter()
                .chain(removing(false))
                .map(|(at, segment)| {
                    let effect = live[at];
                    let copy = copied(self.whole, &whole, |rows| {
                        let segment = segment?;
                        placed(effect, segment, taken_hold(rows, log, effect, segment)?)
                    });
                    let Some(copy) = copy else {
                        return Ok(false);
                    };
                    let lands = copied(self.whole, &whole, |rows| {
                        lands_together(rows, log, &[(effect, copy.clone())], &mut *search)
                    })?;
                    // Beside rows read as other copies, the rows as they stand are
                    // asked as well.
                    if lands && effect.kind == ActionKind::Invalidate && !whole.is_empty() {
                        self.stands(effect, copy, &mut *search)
                    } else {
                        Ok(lands)
                    }
                }),
        )
    }
}

/// What the activated tenure owes the captured entry of `capture`: its
/// class as one reading gives it ([`owed_as_read`]), read twice where an
/// eviction of its label can be a recovery's refusal
/// ([`Capture::refusal`]). Such an eviction refuses the cut's entry, or it
/// evicts a publication that the cut cannot hold, and no row says which.
/// So the entry is classed once with the eviction read as any use is
/// ([`reading`]), and once with it set aside beside a publication that
/// explains it ([`Capture::readings`]). An acknowledged publication that
/// the cut cannot hold explains the eviction in both, which then record
/// it in neither. One class in both readings is the class, and
/// two leave the key undecided ([`Owed::Undecided`]). A search that stops
/// in either reading leaves its reason in `bound`.
fn owed(
    capture: &Capture<'_>,
    search: KeySearch<'_>,
    bound: &std::cell::Cell<Option<Inconclusive>>,
) -> Owed {
    if !capture.whole.iter().any(|row| capture.refusal(row)) {
        return owed_as_read(capture, search, bound);
    }
    let stopped = std::cell::Cell::new(None);
    let aside = Capture {
        aside: true,
        ..*capture
    };
    let recorded = owed_as_read(capture, &mut *search, &stopped);
    let set_aside = owed_as_read(&aside, search, &stopped);
    match stopped.get() {
        Some(reason) => {
            bound.set(Some(reason));
            Owed::Nothing
        }
        None if recorded == set_aside => recorded,
        None => Owed::Undecided,
    }
}

/// What the activated tenure owes the captured entry of `capture` in one
/// reading of its rows.
///
/// The publications of the entry's label that its cut can hold ([`held`])
/// are the candidates for the one it captured. The key search says which of
/// them some legal order of the whole history lands with the others refused
/// ([`Capture::lands`]), with the witness and without it alike:
///
/// - Where one without the witness lands and no effect may have removed the
///   entry under it, the tenure must restore the entry.
/// - Where one without the witness lands and an effect may have removed the
///   entry under each such one, the tenure owes it nothing: the effect
///   excuses the omission, and the publication lets a restore stand.
/// - Where none without the witness lands and one with it does, the entry is
///   live-only.
/// - Where none lands at all, the capture stands for the publication that
///   the history does not name ([`Capture::removed`]), and the entry is
///   live-only in the one case that [`unsupplied_use`] decides.
///
/// The search reads the history as the member does ([`reading`]). Where no
/// candidate lands in an order read that way, with the witness or without
/// it, a timed-out publication of a later tenure that can itself land
/// explains the uses that rule them out ([`Capture::later`]).
///
/// The key model lands a label once. So where the cut can hold a witnessed
/// publication of a captured label of the key ([`Capture::witness`]), and
/// the entry's label is published again behind its capture, no one legal
/// order says which publication a row of the label names, and the entry is
/// [`Owed::Undecided`]: beside an acknowledged publication that the cut
/// cannot hold, and beside a cancelled or timed-out one that the cut cannot
/// hold ([`Capture::again`]), whether or not that one lands: where it
/// stands ahead of a use of the label and the activated tenure restores the
/// label or the publication stands below that tenure, and where no
/// candidate lands at all and it stands ahead of a use or a restore. Where
/// any cut that captured a label of the key can hold a witnessed
/// publication of it, a key whose captured label an earlier tenure that
/// activated from a cut restores, uses or ends is undecided as well while
/// something of the key is open ([`Capture::used_below`]): the joint order
/// is asked inside one activation. A
/// label that the activated tenure attempts and uses and does not restore
/// is read once: the cut's copy is omitted. An acknowledged publication
/// with the witness that the cut cannot hold, below the activated tenure,
/// leaves the entry undecided as well where that tenure uses or restores
/// the label, with any witness of the cut or with none: no recovery can
/// load it, and it explains those rows all the same. With any witness or
/// none, a restore or a use of the activated tenure that stands on no
/// publication that the cut can hold, beside one that the cut cannot hold,
/// leaves the entry undecided too ([`Capture::unfounded`]).
/// One undecided label leaves every captured label of its key undecided
/// ([`classes`]), but for what a restore condemns by itself
/// ([`Owed::NoRestore`]). With no such
/// witness no entry of the key can be live-only but in the case that
/// [`unsupplied_use`] decides, and the entry is required
/// while a publication that lands in the member's reading keeps it.
///
/// A search that stops without an answer leaves the entry neither required
/// nor live-only and its reason in `bound`, unless another publication
/// settles the class or the class is the same whatever it would have
/// answered.
fn owed_as_read(
    capture: &Capture<'_>,
    search: KeySearch<'_>,
    bound: &std::cell::Cell<Option<Inconclusive>>,
) -> Owed {
    let undecided = |reason| {
        bound.set(Some(reason));
        Owed::Nothing
    };
    let own = capture.readings(&[]);
    let (tenure, entry) = (capture.activation.tenure, capture.entry);
    // An acknowledged publication with the witness that the cut cannot hold
    // can be loaded by no recovery, and it explains the rows of the label
    // in the activated tenure all the same.
    let named =
        |row: &&&Row| names_label(row, entry.key(), entry.label) && capture.log.tag(row) == tenure;
    let unloadable = capture.live.iter().any(|row| named(&row))
        && own.0.again.iter().any(|&(row, segment)| {
            row.outcome == Some(Outcome::Acknowledged) && row.provider.is_some() && segment < tenure
        });
    let twice = || {
        (own.0.republished() || capture.again(true)) && capture.witness() || capture.used_below()
    };
    if unloadable || twice() {
        let lands = (own.0.candidates.iter())
            .map(|&(published, _)| capture.lands(&own.1, published, &mut *search));
        let condemned = own.0.witnessed_alone(tenure) && any_held(lands).unwrap_or(false);
        return if condemned {
            Owed::NoRestore
        } else {
            Owed::Undecided
        };
    }
    let witnessed = |published: &&Row| published.provider.is_some();
    let (witnessed, plain): (Vec<&Row>, Vec<&Row>) = (own.0.candidates.iter())
        .map(|&(published, _)| published)
        .partition(witnessed);

    // The reasons that leave open whether a candidate that lands keeps the
    // entry, and whether one lands that an effect may have removed.
    let (mut keeping_stopped, mut other_stopped) = (None, None);
    let mut later = None;
    let settled = loop {
        let (seen, ordered) = later.as_ref().unwrap_or(&own);
        let mut explained = false;
        for &published in &plain {
            let effects = capture.effects(seen, published);
            if explained && effects.is_none() {
                continue;
            }
            let removed = |search: KeySearch<'_>| match &effects {
                None => Ok(true),
                Some(asked) => any_held(
                    asked
                        .iter()
                        .map(|effect| capture.removes(ordered, published, effect, &mut *search)),
                ),
            };
            match capture.lands(ordered, published, &mut *search) {
                Ok(false) => {}
                Ok(true) => match removed(&mut *search) {
                    Ok(false) => return Owed::Restore,
                    Ok(true) => explained = true,
                    Err(reason) => {
                        explained = true;
                        keeping_stopped = keeping_stopped.or(Some(reason));
                    }
                },
                Err(reason) => {
                    let removes = effects.as_ref().is_none_or(|asked| !asked.is_empty());
                    other_stopped = other_stopped.or(removes.then_some(reason));
                    keeping_stopped = keeping_stopped.or(effects.is_some().then_some(reason));
                }
            }
        }
        if explained {
            break Some(Owed::Nothing);
        }
        let lands =
            (witnessed.iter()).map(|published| capture.lands(ordered, published, &mut *search));
        match any_held(lands) {
            Ok(true) => break Some(Owed::Omission),
            Ok(false) => {}
            Err(reason) => return undecided(reason),
        }
        if later.is_some() {
            break None;
        }
        // A row of the activated tenure that stands on nothing the cut can
        // hold, beside a publication that the cut cannot hold.
        match capture.unfounded(&own.1, &mut *search) {
            Ok(false) => {}
            Ok(true) => {
                // A restore from the cut that place alone condemns: an
                // acknowledged invalidation below the tenure covers every
                // publication that the cut can hold, and every later one
                // carries the witness or is covered as well, so no load
                // holds one.
                let covered =
                    |published: &Row| covered_below(capture.whole, capture.log, tenure, published);
                let restored = capture.whole.iter().any(|row| {
                    named(&row)
                        && row.kind == ActionKind::Restore
                        && row.cut == capture.activation.cut
                });
                let witnessed =
                    (own.1.again.iter()).all(|&(row, _)| row.provider.is_some() || covered(row));
                let condemned = restored
                    && witnessed
                    && !own.1.candidates.is_empty()
                    && own
                        .1
                        .candidates
                        .iter()
                        .all(|&(published, _)| covered(published));
                return if condemned {
                    Owed::NoRestore
                } else {
                    Owed::Undecided
                };
            }
            Err(reason) => return undecided(reason),
        }
        if capture.again(false) && capture.witness() {
            return Owed::Undecided;
        }
        match capture.later(capture.above(&own.1), &mut *search) {
            Ok(rows) if rows.is_empty() => break None,
            Ok(rows) => later = Some(capture.readings(&rows)),
            Err(reason) => return undecided(reason),
        }
        // A later tenure explains a use only where no candidate lands
        // without it, which a stopped search leaves open.
        if let Some(reason) = keeping_stopped.or(other_stopped) {
            return undecided(reason);
        }
    };
    // The class where no candidate that a stopped search left open lands,
    // and every removal that one left open holds. Where no candidate lands
    // and nothing that a load can hold supplies a use, the witnessed
    // publication behind the capture alone explains it.
    let unsupplied = (later.is_none())
        .then(|| {
            let first = (capture.firsts.iter()).find(|&&(by, _)| by == tenure);
            let first = first.and_then(|&(_, first)| first);
            let (whole, log) = (capture.whole, capture.log);
            unsupplied_use(whole, log, capture.activation, entry, first, &mut *search)
        })
        .flatten();
    let named_or_taken = !own.1.candidates.is_empty() || capture.taken();
    let settled = match (settled, unsupplied) {
        // An effect excuses the omission, and only a disputed publication
        // could supply the tenure's use of the label.
        (Some(Owed::Nothing), Some(Unsupplied::Disputed)) => Owed::Undecided,
        (Some(class), _) => class,
        (None, Some(Unsupplied::Read)) if named_or_taken => Owed::Omission,
        (None, Some(Unsupplied::Read | Unsupplied::Ended)) => Owed::Undecided,
        (None, disputed) => match capture.removed(&own, &mut *search) {
            Ok(true) if disputed.is_some() => Owed::Undecided,
            Ok(true) => Owed::Nothing,
            Ok(false) => Owed::Restore,
            Err(reason) => return undecided(reason),
        },
    };
    let open = (keeping_stopped.filter(|_| settled != Owed::Restore))
        .or(other_stopped.filter(|_| settled != Owed::Nothing));
    open.map_or(settled, undecided)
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
/// own key.
pub(super) fn damaged_before(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    captured: Option<Ordinal>,
    serving: Option<Ordinal>,
    names: impl Fn(&Row) -> bool,
) -> bool {
    rows.iter().any(|row| {
        row.kind == ActionKind::Damaged
            && row.records_event()
            && row.responded > captured
            && serving.is_none_or(|serving| row.responded < Some(serving))
            && log.tag(row) <= activation.tenure
            && names(row)
    })
}

/// [`damaged_before`] bounded by the first lookup `activation`'s tenure
/// answered.
fn damaged_before_serving(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    captured: Option<Ordinal>,
    names: impl Fn(&Row) -> bool,
) -> bool {
    let serving = first_lookup(rows, log, activation);
    damaged_before(rows, log, activation, captured, serving, names)
}

/// Whether `damage` accounts for the loss of `entry` when `activation` is
/// judged. It does where a row of `refused`, the activation's [`refusals`],
/// names its unit, and it stands ahead of each of them and of the tenure's
/// first answered lookup, whatever units the entry holds. It
/// does as well where it names the entry's row
/// unit or payload unit and nothing retired it. Evidence that the
/// named unit was read whole after the damage row retires it: for the row
/// unit, a restore of the entry recorded after the row, before the
/// activation or in its tenure; for the payload unit, a complete delivery of
/// the entry's label whose lookup was invoked after the row and that
/// responded before the activation. Evidence from after the activation, in
/// a later tenure, judges only later activations.
/// A restore reads the row unit on which the restore's cut captured the
/// entry, so only a restore from a cut that captured the entry on the
/// damaged unit retires the row.
pub(super) fn damages(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    refused: &[&Row],
    damage: &Row,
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
    let after = |row: &Row| row.responded > damage.responded;
    let of_entry = |row: &Row| row.key() == entry.key() && row.label == entry.label;
    if unit == row_unit {
        let read_unit = |restore: &Row| {
            rows.iter().any(|capture| {
                capture.kind == ActionKind::Captured
                    && capture.records_event()
                    && capture.cut == restore.cut
                    && of_entry(capture)
                    && capture.captured_units.map(|(row_unit, _)| row_unit) == Some(unit)
            })
        };
        return !rows.iter().any(|row| {
            row.kind == ActionKind::Restore
                && row.records_event()
                && of_entry(row)
                && after(row)
                && (row.responded < Some(activation.at) || log.tag(row) == activation.tenure)
                && read_unit(row)
        });
    }
    let invoked_after = |op| {
        rows.iter().any(|lookup| {
            lookup.kind == ActionKind::Lookup
                && lookup.op == op
                && lookup.invoked > damage.responded
        })
    };
    unit == payload
        && !rows.iter().any(|row| {
            row.kind == ActionKind::Deliver
                && row.outcome == Some(Outcome::Complete)
                && of_entry(row)
                && row.responded < Some(activation.at)
                && invoked_after(row.op)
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

/// Whether `row` marks the place of the first restore from its cut by
/// `activation`'s tenure, in a history that leaves out the restored key: a
/// cut record behind the activation that carries the activated tenure and
/// names the activated cut.
fn marks_first_restore(row: &Row, activation: &Activation) -> bool {
    row.kind == ActionKind::CutRecorded
        && row.records_event()
        && row.tenure == Some(activation.tenure)
        && row.cut.is_some()
        && row.cut == activation.cut
        && row.responded > Some(activation.at)
}

/// The response ordinal of the first restore of any key from the activated
/// cut by `activation`'s tenure, or `None` where it restores nothing from
/// it. A history that holds some of the keys names a restore of another one
/// by its mark ([`marks_first_restore`]). The mark is a row of that history,
/// so one ordering places it among the evictions, and it restores no entry.
fn first_restore(rows: &[&Row], log: &ActivationLog, activation: &Activation) -> Option<Ordinal> {
    let restores = |row: &Row| {
        row.kind == ActionKind::Restore
            && row.records_event()
            && log.tag(row) == activation.tenure
            && row.cut == activation.cut
    };
    (rows.iter())
        .filter(|row| restores(row) || marks_first_restore(row, activation))
        .filter_map(|row| row.responded)
        .min()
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
/// entry from the cut, as a restore or the mark in its first restore's place
/// shows ([`marks_first_restore`]), answered a live lookup with an outcome
/// that carries information, ended an entry's visibility, wrote, or
/// acknowledged a live fill.
fn uses_cut(rows: &[&Row], log: &ActivationLog, tenure: Tenure, cut: CutId) -> bool {
    let marked = |row: &Row| {
        (log.activations().iter()).any(|by| by.tenure == tenure && marks_first_restore(row, by))
    };
    rows.iter().any(|row| {
        let restored = (row.kind == ActionKind::Restore || marked(row)) && row.cut == Some(cut);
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
        names_label(row, self.entry.key(), self.entry.label)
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

    /// Whether `row`, a cancelled or timed-out publication with an
    /// unrecorded target, may take its sample in `tenure`. A hit, an
    /// expired lookup, a restore, an expiry, an eviction or a visibility
    /// end of a label needs a publication of that label to take hold. When
    /// such a use matches `row`'s key and label and `row` is the key's only
    /// publication of that label that may take hold, `row` lands in its
    /// fill's segment ([`segments`]) and samples that segment's clock.
    fn may_sample_in(&self, row: &Row, tenure: Tenure) -> bool {
        let (key, label) = (row.key(), row.label);
        let used = (self.live.iter()).any(|used| names_label(used, key, label));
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
    /// hold its sample, [`sampled_in`], and in which it may take
    /// that sample, [`Member::may_sample_in`]); an eviction or an
    /// expiry of the member recorded in `tenure`; a visibility end of the
    /// member recorded in `tenure` and
    /// caused by eviction, collision collateral or grace end; or an
    /// invalidation that can cover the publication. A restore of the member
    /// in `tenure` that [`precedes`] orders after such a removal and before
    /// `ended` makes the label resident again ([`resupplied`]), so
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
                    && sampled_in(self.live, self.log, row, tenure)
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
            && !resupplied(self.live, self.log, self.entry, (row, ended), tenure)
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
            && sampled_in(self.live, self.log, publication, tenure)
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
    /// ([`resupplied`]), or [`Member::ahead_of_fill`] orders the
    /// removal before `capture` whenever that removal selects the member
    /// resident.
    fn filled_behind(&self, eviction: &Row, capture: &Row, tenure: Tenure) -> bool {
        let selects = |removal: &Row| {
            std::ptr::eq(removal, eviction)
                || !self.removes(removal, tenure)
                || precedes(self.live, eviction, removal, tenure, self.log)
                || resupplied(self.live, self.log, self.entry, (removal, eviction), tenure)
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

/// Whether the sample of `row`, an effect with an unrecorded target,
/// satisfies the inclusive clock bounds of every placement in `tenure`
/// ([`placements`]).
fn sampled_in(live: &[&Row], log: &ActivationLog, row: &Row, tenure: Tenure) -> bool {
    samples_within(live, log, row, (log.place(row), log.latest(row)), tenure)
}

/// Whether the sample of `row` satisfies the inclusive clock bounds that the
/// rows of every key set in `tenure`, among the placements from `place` up
/// to `latest`.
fn samples_within(
    live: &[&Row],
    log: &ActivationLog,
    row: &Row,
    (place, latest): (Place, Tenure),
    tenure: Tenure,
) -> bool {
    let Some(sample) = row.sample() else {
        return true;
    };
    (placements(live, row, place, latest, log).iter())
        .filter(|placement| placement.tenure == tenure)
        .all(|placement| {
            placement.floor.is_none_or(|floor| floor <= sample)
                && (placement.ceiling).is_none_or(|ceiling| sample <= ceiling.sample)
        })
}

/// A copy of `publication` decided as `outcome` in `segment` at the end of
/// its landing window, with its invocation and its clock sample.
fn decided(publication: &Row, segment: Tenure, outcome: Outcome) -> Row {
    let mut decided = publication.clone();
    decided.outcome = Some(outcome);
    decided.tenure = Some(segment);
    decided.responded = Some(Ordinal(publication.interval().1));
    decided.custody_end = None;
    decided
}

/// `read` over `live` with each row that `copies` names read as its copy.
fn copied<T>(live: &[&Row], copies: &[(&Row, Row)], read: impl FnOnce(&[&Row]) -> T) -> T {
    if copies.is_empty() {
        return read(live);
    }
    let rows: Vec<&Row> = (live.iter())
        .map(|&row| {
            let copy = copies.iter().find(|(known, _)| std::ptr::eq(*known, row));
            copy.map_or(row, |(_, copy)| copy)
        })
        .collect();
    read(&rows)
}

/// The landed copy of `publication` ([`decided`]): acknowledged, in the
/// segment of its fill, which is the one segment the key model lands it in.
/// `None` where [`segments`] or the publication's own clock sample
/// ([`sampled_in`]) rules the landing out.
fn landed(live: &[&Row], log: &ActivationLog, publication: &Row) -> Option<Row> {
    let (segment, _) = segments(live, publication, log)?;
    sampled_in(live, log, publication, segment)
        .then(|| decided(publication, segment, Outcome::Acknowledged))
}

/// The copy of `effect` in which it took hold: a publication landed
/// ([`landed`]), or an invalidation acknowledged in `segment`.
fn taken_hold(live: &[&Row], log: &ActivationLog, effect: &Row, segment: Tenure) -> Option<Row> {
    if effect.kind == ActionKind::Invalidate {
        Some(decided(effect, segment, Outcome::Acknowledged))
    } else {
        landed(live, log, effect)
    }
}

/// `read` over `live` with the landed copy of `publication` in its place, or
/// `None` where it cannot land ([`landed`]). An acknowledged publication
/// refuses every cancelled or timed-out one of its label, so `read` sees no
/// other publication of the label that may take hold.
fn landing<T>(
    live: &[&Row],
    log: &ActivationLog,
    publication: &Row,
    read: impl FnOnce(&[&Row], &Row) -> T,
) -> Option<T> {
    let copies = [(publication, landed(live, log, publication)?)];
    Some(copied(live, &copies, |rows| read(rows, &copies[0].1)))
}

/// Whether the cut of captured `entry` can hold `published`, a publication
/// of its key and label that may take hold in `segment`: in the tenure of
/// the capture or below it, invoked ahead of the capture's response, and
/// where its sample fits ([`sampled_in`]).
fn held(live: &[&Row], log: &ActivationLog, entry: &Row, published: &Row, segment: Tenure) -> bool {
    segment <= log.tag(entry)
        && published.invoked < entry.responded
        && sampled_in(live, log, published, segment)
}

/// A copy of `row`, a use of a label, that records nothing. It keeps its
/// place in real time and its clock sample.
fn unrecorded(row: &Row) -> Row {
    let mut copy = row.clone();
    copy.outcome = Some(Outcome::NoInformation(NoInformation::Refused));
    copy
}

/// A copy of `row`, a publication that may take hold in `segment`, refused.
/// It keeps its place in real time, and its clock sample where the row's
/// clock domain was known: a sample whose tenure was open orders nothing.
fn refused(log: &ActivationLog, row: &Row, segment: Tenure) -> Row {
    let refused = Outcome::NoInformation(NoInformation::Refused);
    let mut copy = decided(row, segment, refused);
    if log.clock_domain(row) != Some(segment) {
        copy.clock = None;
    }
    copy
}

/// `read` over `live` with each publication of `entry`'s key and label that
/// `refuse` selects refused ([`refused`]).
fn refusing<T>(
    live: &[&Row],
    log: &ActivationLog,
    entry: &Row,
    refuse: impl Fn(&Row, Tenure) -> bool,
    read: impl FnOnce(&[&Row]) -> T,
) -> T {
    let refused: Vec<(&Row, Row)> = (publications(live, log, entry).into_iter())
        .filter(|&(row, segment)| refuse(row, segment))
        .map(|(row, segment)| (row, refused(log, row, segment)))
        .collect();
    copied(live, &refused, read)
}

/// The copies of `first` and `last`, landed in one segment with overlapping
/// intervals, for the ways in which an order can place `first` ahead of
/// `last`: each pair ends `first` at one ordinal and starts `last` behind it.
///
/// Every order that places them so agrees with one of the pairs. Between two
/// ends of other rows the latest ordinal stands for each one, since an
/// earlier one puts `first` ahead of more rows and `last` behind the same
/// ones. A pair in which a copy's sample no longer fits the segment's clock
/// is left out: the key search orders the samples of one key alone. So is a
/// pair in which a copy that publishes would start behind a sample of the
/// segment, of any key, at or past its deadline ([`sample_before_in`]): a
/// publication takes no effect there.
fn ahead_of(rows: &[&Row], log: &ActivationLog, first: &Row, last: &Row) -> Vec<(Row, Row)> {
    let segment = log.tag(first);
    let ((begun, ended), (behind, until)) = (first.interval(), last.interval());
    let from = begun.max(behind.saturating_sub(1));
    let to = ended.min(until.saturating_sub(1));
    let ends = (rows.iter()).map(|row| row.interval().1);
    let ends = ends.filter(|&end| from < end && end <= to);
    let splits: std::collections::BTreeSet<u32> =
        (ends.map(|end| end - 1).chain((from <= to).then_some(to))).collect();
    // Above every tenure, so that the segment is one placement of several.
    let latest = Tenure {
        g: u64::MAX,
        a: u64::MAX,
    };
    let fits =
        |copy: &Row| samples_within(rows, log, copy, (Place::AtLeast(segment), latest), segment);
    let lapsed = |copy: &Row| {
        let sample = sample_before_in(rows, copy, segment, log).map(ClockSample::Seconds);
        matches!(copy.kind, ActionKind::Publish | ActionKind::Replace)
            && expired(copy.deadline, sample)
    };
    let copies = splits.into_iter().map(|split| {
        let (mut first, mut last) = (first.clone(), last.clone());
        first.responded = Some(Ordinal(split));
        last.invoked = Some(Ordinal(split + 1));
        (first, last)
    });
    copies
        .filter(|(first, last)| fits(first) && fits(last) && !lapsed(first) && !lapsed(last))
        .collect()
}

/// Whether nothing opposes the landing of cancelled or timed-out
/// invalidation `row` in `segment`: every order that refuses it stays legal
/// with it landed. A row opposes it where it selects a label of the key in
/// `segment` or above, which the invalidation may cover, or is a publication
/// in `segment`, acknowledged or one that may land, from a fill that the
/// invalidation may revoke, unless every order places that row first. A
/// visibility end of its label can need the one that may land.
fn unopposed(rows: &[&Row], log: &ActivationLog, row: &Row, segment: Tenure) -> bool {
    !rows.iter().any(|&other| {
        let at = log.tag(other);
        let publishes = matches!(other.kind, ActionKind::Publish | ActionKind::Replace)
            && (other.outcome == Some(Outcome::Acknowledged) || other.may_land())
            && other.key() == row.key()
            && at == segment;
        (publishes || (selects_published(other, row.key()) && at >= segment))
            && !(at == segment && precedes(rows, other, row, segment, log))
    })
}

/// Whether some legal order of the key's operations lands each row of
/// `effects`, a publication or an invalidation beside its landed copy
/// ([`decided`]), and refuses every other cancelled or timed-out publication
/// of each label that they publish. The rows are of one key.
///
/// A landed publication refuses each rival by itself, since a label
/// publishes once. The rivals' landings are cleared to spare the search the
/// branches in which one of them lands first, none of which ends in a legal
/// order. Every other cancelled or timed-out effect stays open.
fn lands_together(
    live: &[&Row],
    log: &ActivationLog,
    effects: &[(&Row, Row)],
    search: KeySearch<'_>,
) -> Result<bool, Inconclusive> {
    let Some(key) = effects.first().and_then(|(row, _)| row.key()) else {
        return Ok(false);
    };
    let publication = |row: &Row| matches!(row.kind, ActionKind::Publish | ActionKind::Replace);
    let judged = copied(live, effects, |rows| {
        let derived = Derived::of(rows, log);
        let ops = key_ops(rows, &derived, key);
        let constrain = |ops: &[&Row]| {
            let mut constraints = constraints(rows, ops, log);
            for (op, constraint) in ops.iter().zip(&mut constraints) {
                let rival = publication(op)
                    && (effects.iter())
                        .any(|(_, copy)| publication(copy) && copy.label == op.label)
                    && !(effects.iter()).any(|(_, copy)| std::ptr::eq(copy, *op));
                if rival {
                    constraint.landings.clear();
                }
            }
            constraints
        };
        derived.judged(&ops, |ops| search(key, ops, &constrain, Start::Fresh))
    });
    Ok(judged?.is_ok())
}

/// [`lands_together`] for `publication` alone, where nothing rules its
/// landing out ahead of the search ([`landed`]).
fn lands_alone(
    live: &[&Row],
    log: &ActivationLog,
    publication: &Row,
    search: KeySearch<'_>,
) -> Result<bool, Inconclusive> {
    landed(live, log, publication).map_or(Ok(false), |copy| {
        lands_together(live, log, &[(publication, copy)], search)
    })
}

/// Whether some legal order lands one publication of each of `labels` and
/// refuses every other cancelled or timed-out publication of those labels
/// ([`lands_together`]). Each of `labels` holds publications of one label,
/// all of one key.
fn lands_one_of_each(
    live: &[&Row],
    log: &ActivationLog,
    labels: &[&[&Row]],
    search: KeySearch<'_>,
) -> Result<bool, Inconclusive> {
    let labels: Vec<_> = (labels.iter())
        .map(|publications| landings_of(live, log, publications))
        .collect();
    let labels: Vec<&[Explanation<'_>]> = labels.iter().map(Vec::as_slice).collect();
    holds_one_of_each(live, log, &labels, search)
}

/// One way to explain a label: the rows that an order lands for it, each
/// beside its copy ([`lands_together`]).
type Explanation<'r> = Vec<(&'r Row, Row)>;

/// Each of `publications` that can land ([`landed`]) as an explanation by
/// itself.
fn landings_of<'r>(
    live: &[&Row],
    log: &ActivationLog,
    publications: &[&'r Row],
) -> Vec<Explanation<'r>> {
    (publications.iter())
        .filter_map(|&row| Some(vec![(row, landed(live, log, row)?)]))
        .collect()
}

/// `choice` with the rows of `explanation` beside it, or `None` where the
/// two cannot hold in one order. A row of both stands once, where both land
/// it in one segment: it starts no earlier and ends no later than either
/// asks, so it stays behind and ahead of what each places around it.
fn joined<'r>(
    choice: &[(&'r Row, Row)],
    explanation: &[(&'r Row, Row)],
) -> Option<Explanation<'r>> {
    let mut joined = choice.to_vec();
    for (row, copy) in explanation {
        let Some((_, known)) = (joined.iter_mut()).find(|(known, _)| std::ptr::eq(*known, *row))
        else {
            joined.push((*row, copy.clone()));
            continue;
        };
        known.invoked = [known.invoked, copy.invoked].into_iter().flatten().max();
        known.responded = [known.responded, copy.responded]
            .into_iter()
            .flatten()
            .min();
        let empty = known
            .invoked
            .zip(known.responded)
            .is_some_and(|(from, to)| to < from);
        if known.tenure != copy.tenure || empty {
            return None;
        }
    }
    Some(joined)
}

/// Whether some legal order holds one explanation of each of `labels`
/// together ([`lands_together`]). Each of `labels` holds the explanations of
/// one label, all of one key.
fn holds_one_of_each(
    live: &[&Row],
    log: &ActivationLog,
    labels: &[&[Explanation<'_>]],
    search: KeySearch<'_>,
) -> Result<bool, Inconclusive> {
    let mut choices: Vec<Explanation<'_>> = vec![Vec::new()];
    for explanations in labels {
        choices = (choices.iter())
            .flat_map(|choice| {
                (explanations.iter()).filter_map(|explanation| joined(choice, explanation))
            })
            .collect();
    }
    any_held((choices.iter()).map(|choice| lands_together(live, log, choice, &mut *search)))
}

/// The first hit of `activation`'s tenure that revives an entry of
/// `dropped`'s cut, which its own tenure gave up at `at`. A hit of an entry
/// that cut captured stands where the tenure can hold its label by a restore
/// from a cut that carries it or by a publication behind the drop
/// ([`Member::held`]) that some legal order lands. Two hits of two labels of
/// one key stand where one legal order lands what holds both; where none
/// does, the later hit revives its entry. A search that stops without an
/// answer lets the hit stand and leaves its reason in `bound`.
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
    let hits = live.iter().filter_map(|&hit| {
        let served = hit.kind == ActionKind::Lookup
            && hit.outcome == Some(Outcome::Hit)
            && log.tag(hit) == tenure;
        let of_hit =
            |entry: &&&Row| served && hit.acquired_key() == entry.key() && hit.label == entry.label;
        Some((hit, *captured.iter().find(of_hit)?))
    });
    let hits: Vec<(&Row, &Row)> = hits.collect();
    // What can have the tenure hold a hit's entry: restores alone, or one
    // publication of its label behind the drop beside them.
    let landings = |entry: &Row| -> Vec<Option<&Row>> {
        let publications = live.iter().copied().filter(|row| {
            matches!(row.kind, ActionKind::Publish | ActionKind::Replace)
                && row.key() == entry.key()
                && row.label == entry.label
                && segments(&live, row, log).is_some_and(|(_, high)| high > dropped.tenure)
        });
        std::iter::once(None)
            .chain(publications.map(Some))
            .collect()
    };
    let holds = |(hit, entry): (&Row, &Row), landed: Option<&Row>, search: KeySearch<'_>| {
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
            (Ok(true), Some(publication)) => lands_alone(&live, log, publication, search),
            (held, _) => held,
        }
    };
    let stands = |held: Result<bool, Inconclusive>| {
        held.unwrap_or_else(|reason| {
            bound.set(Some(reason));
            true
        })
    };
    let mut held = |hit: (&Row, &Row)| {
        let landings = landings(hit.1).into_iter();
        stands(any_held(
            landings.map(|landed| holds(hit, landed, &mut *search)),
        ))
    };
    let unheld = hits.iter().position(|&hit| !held(hit));
    // Two labels of one key are held in one legal order or not at all.
    let mut together = |later: (&Row, &Row), earlier: (&Row, &Row)| {
        let landings_of_earlier = landings(earlier.1);
        let choices = landings(later.1).into_iter().map(|landed| {
            if holds(later, landed, &mut *search)? {
                any_held(landings_of_earlier.iter().map(|&beside| {
                    if !holds(earlier, beside, &mut *search)? {
                        return Ok(false);
                    }
                    let (Some(landed), Some(beside)) = (landed, beside) else {
                        return Ok(true);
                    };
                    lands_one_of_each(&live, log, &[&[landed], &[beside]], &mut *search)
                }))
            } else {
                Ok(false)
            }
        });
        stands(any_held(choices))
    };
    let apart =
        (hits[..unheld.unwrap_or(hits.len())].iter().enumerate()).position(|(at, later)| {
            let mut others = hits[..at]
                .iter()
                .filter(|(_, other)| other.key() == later.1.key() && other.label != later.1.label);
            others.any(|&earlier| !together(*later, earlier))
        });
    let hit = hits[apart.or(unheld)?].0;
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
/// Each search runs under the standing budget of one key ([`per_key_search`]), and one that leaves an entry's class open keeps its reason in `bound` ([`owed`]).
pub(super) fn retained_set<'r>(
    rows: &[&'r Row],
    log: &ActivationLog,
    activation: &Activation,
    bound: &std::cell::Cell<Option<Inconclusive>>,
) -> Vec<&'r Row> {
    let Some(cut) = activation.cut else {
        return Vec::new();
    };
    if dropped_by(rows, log, activation).is_some() {
        return Vec::new();
    }
    classes(
        rows,
        log,
        activation,
        (cut, false),
        &mut per_key_search,
        bound,
    )
    .into_iter()
    .filter_map(|(entry, owed)| (owed == Owed::Restore).then_some(entry))
    .collect()
}

/// A [`KeySearch`] under the standing budget of one key, as the whole check
/// runs each of its own.
fn per_key_search(
    _: KeyId,
    ops: &[&Row],
    constrain: ConstraintsOf<'_>,
    _: Start,
) -> Result<Result<(), Violation>, Inconclusive> {
    linearize(ops, &constrain(ops), &mut SearchBudget::per_key())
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

/// Each entry `cut` captured before `activation`, with what the activated
/// tenure owes it ([`owed`]); nothing for an entry without a label.
/// `whatever` says how a restore behind an end is read ([`undone`]).
fn classes<'r>(
    rows: &[&'r Row],
    log: &ActivationLog,
    activation: &Activation,
    (cut, whatever): (CutId, bool),
    search: KeySearch<'_>,
    bound: &std::cell::Cell<Option<Inconclusive>>,
) -> Vec<(&'r Row, Owed)> {
    let live: Vec<&Row> = rows
        .iter()
        .copied()
        .filter(|row| !row.evidence.is_recovery())
        .collect();
    let captured = captured_in(rows, activation, cut);
    let every = captures(rows);
    let firsts = first_restores(rows, log);
    let mut classes: Vec<(&Row, Owed)> = (captured.iter())
        .map(|&entry| {
            let owed = if entry.label.is_some() {
                let capture = Capture {
                    live: &live,
                    whole: &live,
                    log,
                    activation,
                    captured: &captured,
                    every: &every,
                    firsts: &firsts,
                    entry,
                    aside: false,
                    whatever,
                };
                owed(&capture, &mut *search, bound)
            } else {
                Owed::Nothing
            };
            (entry, owed)
        })
        .collect();
    // An undecided label leaves every captured label of its key undecided.
    // A live-only one whose every publication below the tenure carries the
    // witness keeps that a restore of it fails.
    let open = |class: Owed| matches!(class, Owed::Undecided | Owed::NoRestore);
    let undecided: Vec<&Row> = (classes.iter())
        .filter_map(|&(entry, class)| open(class).then_some(entry))
        .collect();
    for (entry, class) in &mut classes {
        let spreads = undecided.iter().any(|known| known.key() == entry.key());
        if entry.label.is_none() || open(*class) || !spreads {
            continue;
        }
        let alone = *class == Owed::Omission
            && reading(&live, log, entry, &[]).witnessed_alone(activation.tenure);
        *class = if alone {
            Owed::NoRestore
        } else {
            Owed::Undecided
        };
    }
    if let Some(first) = undecided.first() {
        bound.set(Some(Inconclusive::Republished { op: first.op }));
    }
    classes
}

/// Whether the exclusion of `entry` rests on a publication, replacement or
/// invalidation whose outcome is unknown. `entry` is a labelled entry that
/// `activation`'s cut captured and that the retained set of `activation`
/// over `rows` leaves out. The reduced rows leave out each such cancelled
/// or timed-out row, except the publications and replacements of a captured
/// key and label. On them the set keeps the entry, or the entry is
/// live-only while the whole history does not make it so: the clock sample
/// of a row left out can be what rules out the witnessed publication. A
/// history that holds no such row has no such entry.
/// A captured entry's own publications stay: the capture shows that a
/// publication of that label landed, and the publication's version decides
/// which interval invalidations cover the entry. So where which of two
/// attempts at the key's other captured label landed decides whether an
/// entry was superseded, the entry is no unknown exclusion.
/// The key search still orders the whole history in both views ([`owed`]): a
/// row left out can be what explains a hit, ends a fill or carries a sample.
/// A search that leaves the entry's class open keeps its reason in `bound`,
/// so the caller asks where it reads the answer and nowhere else.
pub(super) fn excluded_by_unknown(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    entry: &Row,
    bound: &std::cell::Cell<Option<Inconclusive>>,
) -> bool {
    let Some(cut) = activation.cut else {
        return false;
    };
    if entry.label.is_none()
        || !rows.iter().any(|row| row.pending_effect())
        || dropped_by(rows, log, activation).is_some()
    {
        return false;
    }
    let captured = captured_in(rows, activation, cut);
    let own = |row: &Row| {
        matches!(row.kind, ActionKind::Publish | ActionKind::Replace)
            && captured
                .iter()
                .any(|entry| entry.key() == row.key() && entry.label == row.label)
    };
    let live: Vec<&Row> = rows
        .iter()
        .copied()
        .filter(|row| !row.evidence.is_recovery())
        .collect();
    let known: Vec<&Row> = live
        .iter()
        .copied()
        .filter(|row| !row.pending_effect() || own(row))
        .collect();
    if known.len() == live.len() {
        return false;
    }
    let read = |view: &[&Row]| {
        owed_in(
            view,
            &live,
            log,
            activation,
            (&captured, rows),
            entry,
            bound,
        )
    };
    match read(&known) {
        Owed::Restore => true,
        Owed::Omission => read(&live) != Owed::Omission,
        // The view can leave the entry undecided behind a pass of `check`,
        // where it holds fewer rows than gave the two readings of an
        // eviction one class. It names no unknown exclusion then.
        Owed::Nothing | Owed::Undecided | Owed::NoRestore => false,
    }
}

/// What `activation`'s tenure owes captured `entry` ([`owed`]) where `view`
/// names the candidates and the removing effects and the key search orders
/// `whole`, under the standing budget of one key. `captured` holds the
/// entries of the activation's cut and `rows` every row of the history.
fn owed_in(
    view: &[&Row],
    whole: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    (captured, rows): (&[&Row], &[&Row]),
    entry: &Row,
    bound: &std::cell::Cell<Option<Inconclusive>>,
) -> Owed {
    let capture = Capture {
        live: view,
        whole,
        log,
        activation,
        captured,
        every: &captures(rows),
        firsts: &first_restores(rows, log),
        entry,
        aside: false,
        whatever: false,
    };
    owed(&capture, &mut per_key_search, bound)
}

/// Whether `activation`'s tenure must restore captured `entry`
/// ([`Owed::Restore`]) once the rows of `without` are left out of the rows
/// that name the candidates and the removing effects. The key search still
/// orders the whole history, as it does for [`excluded_by_unknown`]: a row
/// left out can be what explains a hit or carries a sample, and it makes no
/// decided key undecided. An activation whose tenure dropped its cut
/// ([`dropped_by`]) retains nothing. A search that leaves the entry's class
/// open keeps its reason in `bound`.
pub(super) fn retained_without(
    rows: &[&Row],
    without: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    entry: &Row,
    bound: &std::cell::Cell<Option<Inconclusive>>,
) -> bool {
    let Some(cut) = activation.cut else {
        return false;
    };
    if entry.label.is_none() || dropped_by(rows, log, activation).is_some() {
        return false;
    }
    let live: Vec<&Row> = rows
        .iter()
        .copied()
        .filter(|row| !row.evidence.is_recovery())
        .collect();
    let left_out = |row: &&Row| without.iter().any(|out| std::ptr::eq(*out, *row));
    let view: Vec<&Row> = live.iter().copied().filter(|row| !left_out(row)).collect();
    let captured = captured_in(rows, activation, cut);
    owed_in(
        &view,
        &live,
        log,
        activation,
        (&captured, rows),
        entry,
        bound,
    ) == Owed::Restore
}

/// Judges what each activation of `rows` owes the entries that its cut
/// captured ([`judge_as_read`]), in every reading of the rows, and gives a
/// verdict only where every reading gives it.
///
/// The first reading is the rows as they stand. The key search lands a
/// label once, so behind what took an earlier publication of a label out,
/// a later attempt at the label cannot stand, though it may have landed.
/// Some such points give one reading more ([`readings`]), behind a
/// capture of the label
/// where the first reading fails or for an omission alone, and a restore
/// that may have brought another publication, or one of the end's own
/// tenure that overlaps the end, gives one, in which the
/// restore undoes the end whatever it brought ([`restored_in_doubt`]).
/// A cancelled or timed-out invalidation that a live row shows to have
/// taken no hold gives each point one copy of its reading more, in which
/// every such cover of the key records
/// nothing, and an end that was invoked ahead of an activation from a cut
/// and answers behind it gives one in which its response stands ahead of
/// it ([`answered_behind`]).
///
/// Where every reading fails, the first one's failure is reported. Where
/// every reading passes with no reason, the history passes. In every
/// other case the verdict is Inconclusive: by the reason of a reading that
/// stopped or was undecided, or by [`Inconclusive::Republished`] at the
/// capture of the label, or at the later attempt where no capture names
/// it, or at an end across an activation where no capture names its
/// label. So the other readings turn a pass or a failure into undecided and
/// nothing else. The obligation counts are the first reading's. A history
/// with no second publication row of a label has no reading at a point,
/// and one with no recorded restore, or no recorded end but an expiry,
/// has none of a restore in doubt: one pass over its rows finds that.
pub(crate) fn judge_retention(
    rows: &[&Row],
    log: &ActivationLog,
    activations: &mut Activations,
    search: KeySearch<'_>,
) -> Result<Option<Inconclusive>, Violation> {
    let first = judge_as_read(rows, false, log, activations, &mut *search);
    if matches!(first, Ok(Some(_))) {
        return first;
    }
    let mut labels = std::collections::HashSet::new();
    let (mut again, mut restored, mut ended) = (false, false, false);
    for row in rows {
        match row.kind {
            ActionKind::Publish | ActionKind::Replace if !row.evidence.is_recovery() => {
                again |= !labels.insert((row.key(), row.label));
            }
            ActionKind::Restore => restored |= row.records_event(),
            ActionKind::Evict | ActionKind::VisibilityEnded => {
                ended |= row.records_event() && !records_expiry(row);
            }
            _ => {}
        }
    }
    let at_points = if again {
        readings(rows, log, first.as_ref().err())
    } else {
        Vec::new()
    };
    let in_doubt = if restored && ended {
        restored_in_doubt(rows, log)
    } else {
        None
    };
    let across = answered_behind(rows, log);
    let others = (at_points.into_iter())
        .map(|(copies, named)| (copies, false, named))
        .chain(in_doubt.map(|named| (Vec::new(), true, named)))
        .chain(
            across
                .into_iter()
                .map(|(copies, named)| (copies, false, named)),
        );
    let (mut own, mut parted) = (None, None);
    for (copies, whatever, named) in others {
        let other = copied(rows, &copies, |rows| {
            let mut counts = Activations::default();
            judge_as_read(rows, whatever, log, &mut counts, &mut *search)
        });
        match (&first, other) {
            (Err(_), Err(_)) | (Ok(None), Ok(None)) => {}
            (_, Ok(Some(reason))) => own = own.or(Some(reason)),
            _ => parted = parted.or(Some(Inconclusive::Republished { op: named })),
        }
    }
    own.or(parted).map_or(first, |reason| Ok(Some(reason)))
}

/// The readings in which an end of a label that was invoked ahead of an
/// activation from a cut and answered behind it has its response just
/// ahead of that activation: the copy of the end's row is moved so, and
/// [`ended_below`] is asked again. As the rows stand such an end ends no
/// residence below
/// the activation, though its tenure is below the
/// activated one and it may have taken effect there. The ends are tried
/// one at a time, and one whose moved response does not stand behind the
/// capture's stays uncounted. Each reading comes
/// with the first recorded capture of the end's label, or with the end
/// where no capture names the label.
fn answered_behind<'r>(rows: &[&'r Row], log: &ActivationLog) -> Vec<(Vec<(&'r Row, Row)>, OpId)> {
    let ends = |row: &&&Row| {
        matches!(
            row.kind,
            ActionKind::Expire | ActionKind::Evict | ActionKind::VisibilityEnded
        ) && row.records_event()
            && !row.evidence.is_recovery()
    };
    let mut readings = Vec::new();
    for &row in rows.iter().filter(ends) {
        let across = |activation: &&Activation| {
            activation.cut.is_some()
                && log.tag(row) < activation.tenure
                && row.interval().0 < activation.at.0
                && Some(activation.at) < row.responded
        };
        for activation in log.activations().iter().filter(across) {
            let mut copy = row.clone();
            copy.responded = Some(Ordinal(activation.at.0 - 1));
            let captured = (rows.iter())
                .find(|capture| {
                    capture.kind == ActionKind::Captured
                        && capture.records_event()
                        && capture.key() == row.key()
                        && capture.label == row.label
                })
                .map(|capture| capture.op);
            readings.push((vec![(row, copy)], captured.unwrap_or(row.op)));
        }
    }
    readings
}

/// When a point of [`readings`] is asked.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// Whatever the first reading gives.
    Always,
    /// Where every publication that the point's reading refuses is
    /// cancelled or timed out.
    Unacknowledged,
}

/// The other readings of `rows` ([`judge_retention`]), each as the rows
/// that it reads as other copies, with the row that names its label: the
/// first capture of the label, or the later attempt where no capture names
/// it. `failure` is the first reading's, if it fails.
///
/// A reading stands at a point between an earlier publication of a label
/// and a later attempt at the same label, ahead of an activation from a
/// cut. A point is what took the earlier publication out, and its kind
/// says when it is asked ([`Asked`]):
///
/// - a recorded end of the label, an acknowledged invalidation of the key
///   and a cold start, the start of a tenure whose activation names no
///   cut, are asked always;
/// - a cancelled or timed-out invalidation of the key, which may have
///   landed, a publication of another label of the key, acknowledged,
///   cancelled or timed out, and the
///   start of a tenure from a cut are asked where
///   every publication that the reading refuses is cancelled or timed
///   out.
///
/// Behind a capture of the label into a cut that some activation names,
/// which shows that the earlier publication landed and on which that
/// activation is judged, a point is asked where the first reading
/// passes for an omission alone, and only where every publication that
/// its reading refuses is cancelled or timed out: the last activation
/// whose cut, as it was activated, held a capture of the label that did
/// not end ahead of the point is judged; that cut held a capture of the
/// label that opened behind the later attempt's start; its
/// tenure records no row of the label, a lookup that acquired its entry
/// among them; no recorded drop names that cut, whether or not the rule
/// of a dropped cut counts it; and no
/// invalidation that reaches the later attempt's version stands behind
/// that attempt or overlaps it; the lifting is judged on that cut. Where it fails, every point is asked where every publication
/// that its reading refuses is cancelled or timed out, the failure is no
/// revived exclusion, and a named cut captured the label behind the later
/// attempt or the failure names another label of the key. In such a
/// reading the captures of the label ahead of the point record nothing,
/// where the cut that the failure is judged on, the failing row's own or
/// the one that its tenure activated, did not capture the label ahead of
/// the point, and every activation that names the capture's cut stands
/// ahead of the failing one, the first activation of the failing
/// capture's cut behind that capture: those activations passed in the
/// first reading. A failure is asked about its own key alone: no point
/// of a label of another key is asked for it, and none where the failing
/// row names no key. A row that stands under the recovery hypothesis is
/// no attempt and no point, but for the start of a tenure. A reading that
/// is asked on a failure alone can turn the failure into an undecided key
/// and nothing else.
///
/// The reading refuses each publication of the label, acknowledged,
/// cancelled or timed out, that ended ahead of its point, the covered
/// ones alone at an invalidation. Where none ended ahead, it refuses the
/// one that opened first among those that the point can refuse, if it
/// opened ahead of the point's response, and that one alone. One that
/// opened inside the window of an invalidation need not have landed
/// ahead of it, so there the invalidation is asked as a point behind a
/// capture is, and where the first reading passes only if it has a range
/// of versions. The reading has
/// each row of the label that opened at or ahead of the point's
/// response, a restore and a hit among them, as recording nothing. Every
/// other publication of the label that did not end ahead of the point is
/// a later attempt, and
/// the point counts where one is left that may have landed: it has a
/// segment to land in below an activation from a cut once the earlier
/// publications are refused ([`publications`]), its sample fits, and no
/// recorded restore of the label stands between the point and the
/// attempt's end. Above every activation from a cut a later attempt
/// changes no cut, and the label's earlier publication refuses it. A
/// place is a tenure and an interval, ordered by tenure first and by time
/// inside one tenure; the start of a tenure is its interval at 0, and a
/// restore that overlaps a point counts as between.
pub(super) fn readings<'r>(
    rows: &[&'r Row],
    log: &ActivationLog,
    failure: Option<&Violation>,
) -> Vec<(Vec<(&'r Row, Row)>, OpId)> {
    type Place = (Tenure, (u32, u32));
    let published = |row: &Row| {
        !row.evidence.is_recovery() && matches!(row.kind, ActionKind::Publish | ActionKind::Replace)
    };
    // Each label's publications, in the order of the labels' first ones.
    let mut places = std::collections::HashMap::new();
    let mut attempts: Vec<Vec<&Row>> = Vec::new();
    for row in rows.iter().copied().filter(|row| published(row)) {
        let place = *places
            .entry((row.key(), row.label))
            .or_insert(attempts.len());
        if place == attempts.len() {
            attempts.push(Vec::new());
        }
        attempts[place].push(row);
    }
    let from_cut = (log.activations().iter())
        .filter_map(|activation| activation.cut.map(|_| activation.tenure))
        .max();
    let at = |row: &Row| -> Place { (log.tag(row), row.interval()) };
    let ahead =
        |first: Place, last: Place| first.0 < last.0 || (first.0 == last.0 && first.1.1 < last.1.0);
    let opened = |first: Place, last: Place| {
        first.0 < last.0 || (first.0 == last.0 && first.1.0 <= last.1.1)
    };
    let mut readings = Vec::new();
    let live: Vec<&Row> = (rows.iter().copied())
        .filter(|row| !row.evidence.is_recovery())
        .collect();
    for label in attempts.iter().filter(|label| label.len() > 1) {
        let named = |row: &Row| row.key() == label[0].key() && row.label == label[0].label;
        let captures: Vec<Place> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Captured && row.records_event() && named(row))
            .filter(|row| {
                let named = |activation: &Activation| activation.cut == row.cut;
                row.cut.is_some() && log.activations().iter().any(named)
            })
            .map(|row| at(row))
            .collect();
        let captured_ahead = |place: Place| captures.iter().any(|&capture| ahead(capture, place));
        // A cancelled or timed-out invalidation of the key that the live
        // rows as they stand force out of every segment where it could
        // land took no hold. A point gives one reading more in which it
        // records nothing: in the point's own reading the row that shows
        // it may record nothing.
        let forced_out = |row: &Row| {
            row.kind == ActionKind::Invalidate
                && row.key() == label[0].key()
                && row.pending_effect()
                && !row.evidence.is_recovery()
                && (landings(&live, row, log).into_iter())
                    .all(|segment| omission_forced(&live, row, segment, log, None))
        };
        // Whether a named cut captured the label behind the start of an
        // attempt at `place`.
        let captured_behind = |place: Place| {
            captures.iter().any(|&(tenure, (start, _))| {
                place.0 < tenure || (place.0 == tenure && place.1.0 < start)
            })
        };
        // Whether the first reading fails another label of the key, and
        // the cut that its failure is judged on: the failing row's own
        // where it is a capture, else the one that the row's tenure
        // activated.
        let failing = failure.and_then(|failure| {
            (rows.iter()).find(|row| row.op == failure.op && row.acquired_key().is_some())
        });
        let other = failing
            .is_some_and(|row| row.acquired_key() == label[0].key() && row.label != label[0].label);
        // A failure is asked about its own key alone, the one that the
        // failing row acquired.
        if failure.is_some() && !failing.is_some_and(|row| row.acquired_key() == label[0].key()) {
            continue;
        }
        let judged = failing.and_then(|row| match row.kind {
            ActionKind::Captured => (log.activations().iter())
                .filter(|activation| row.responded < Some(activation.at))
                .find(|activation| row.cut.is_some() && activation.cut == row.cut),
            _ => (log.activations().iter()).find(|activation| activation.tenure == log.tag(row)),
        });
        let point = |row: &Row| {
            if row.evidence.is_recovery() {
                return None;
            }
            let of_key = row.key() == label[0].key();
            let acknowledged = row.outcome == Some(Outcome::Acknowledged);
            let ends = matches!(
                row.kind,
                ActionKind::Expire | ActionKind::Evict | ActionKind::VisibilityEnded
            ) && row.records_event()
                && named(row);
            let covers = row.kind == ActionKind::Invalidate && of_key;
            let supersedes =
                published(row) && of_key && (acknowledged || row.pending_effect()) && !named(row);
            let cover = match row.covers {
                Some(cover) if covers => cover,
                _ => Cover::All,
            };
            let asked = if ends || (covers && acknowledged) {
                Some(Asked::Always)
            } else if covers && row.pending_effect() {
                Some(Asked::Unacknowledged)
            } else {
                supersedes.then_some(Asked::Unacknowledged)
            };
            asked.map(|asked| (at(row), cover, asked, covers))
        };
        let starts = (log.activations().iter())
            .filter(|activation| activation.op.is_some())
            .map(|activation| {
                let asked = match activation.cut {
                    None => Asked::Always,
                    Some(_) => Asked::Unacknowledged,
                };
                ((activation.tenure, (0, 0)), Cover::All, asked, false)
            });
        let mut points: Vec<(Place, Cover, Asked, bool)> = rows
            .iter()
            .filter_map(|row| point(row))
            .chain(starts)
            .collect();
        points.retain(|&(place, _, _, _)| Some(place.0) < from_cut);
        points.sort_by_key(|&(place, _, _, _)| std::cmp::Reverse((place.0, place.1.1)));
        for (place, cover, asked, covers) in points {
            // Whether the point is asked, whether only where every
            // publication that it refuses is cancelled or timed out, and
            // whether it stands behind a capture of the label.
            let mut behind = captured_ahead(place);
            // Behind a capture, where the rows as they stand pass, the
            // point is asked for an omission alone: it is judged on the
            // last activated cut that captured the label behind the
            // point, whose tenure records no row of the label, and which
            // no tenure dropped.
            let omitted = if behind && failure.is_none() {
                // The captures that the activation's cut held when it was
                // activated, of the label and behind the point.
                let captures = |activation: &&Activation| {
                    activation.cut.is_some_and(|cut| {
                        (captured_in(rows, activation, cut).into_iter())
                            .any(|row| named(row) && !ahead(at(row), place))
                    })
                };
                let silent = |activation: &&Activation| {
                    !rows.iter().any(|row| {
                        let acquired = row.kind == ActionKind::Lookup
                            && row.acquired_key() == label[0].key()
                            && row.label == label[0].label;
                        let of_label =
                            (named(row) || acquired) && log.tag(row) == activation.tenure;
                        let dropped = row.kind == ActionKind::Dropped && row.cut == activation.cut;
                        row.records_event() && (of_label || dropped)
                    })
                };
                let Some(last) = (log.activations().iter()).rev().find(captures) else {
                    continue;
                };
                if !silent(&last) {
                    continue;
                }
                Some(last)
            } else {
                None
            };
            let judged = omitted.or(judged);
            let (asked, mut unacknowledged) = match (behind, failure) {
                (false, _) => (true, asked != Asked::Always),
                (true, None) => (true, true),
                (true, Some(failure)) => (failure.rule.text() != EXCLUSION_REVIVED, true),
            };
            if !asked {
                continue;
            }
            let refusable = |row: &&&Row| {
                let landed = row.outcome == Some(Outcome::Acknowledged) || row.pending_effect();
                published(row) && named(row) && cover.contains(row.version) && landed
            };
            let mut taken: Vec<&Row> = (rows.iter().filter(refusable))
                .filter(|row| ahead(at(row), place))
                .copied()
                .collect();
            if taken.is_empty() {
                let first = (rows.iter().filter(refusable))
                    .min_by_key(|row| (at(row).0, at(row).1.0))
                    .filter(|row| opened(at(row), place));
                // A publication that opened inside the window of a cover
                // need not have landed ahead of the cover: the cover is
                // asked for it as a point behind a capture is.
                let inside =
                    first.is_some_and(|row| covers && !opened(at(row), (place.0, (0, place.1.0))));
                unacknowledged |= inside;
                behind |= inside;
                let revived = failure.map_or(matches!(cover, Cover::All), |failure| {
                    failure.rule.text() == EXCLUSION_REVIVED
                });
                taken.extend(first.copied().filter(|_| !(inside && revived)));
            }
            if taken.is_empty() || (unacknowledged && !taken.iter().all(|row| row.pending_effect()))
            {
                continue;
            }
            let refuses = |row: &Row| taken.iter().any(|taken| taken.op == row.op);
            // Behind a capture, where the first reading fails on a cut
            // that did not capture the label ahead of the point, the
            // captures of the label ahead of the point record nothing.
            let captured =
                |row: &Row| row.kind == ActionKind::Captured && named(row) && ahead(at(row), place);
            let lifted = |row: &Row| {
                let spent = |judged: &Activation| {
                    (log.activations().iter())
                        .filter(|activation| activation.cut == row.cut)
                        .all(|activation| activation.at < judged.at)
                };
                let free = judged.is_some_and(|judged| {
                    judged.cut.is_some()
                        && spent(judged)
                        && !rows
                            .iter()
                            .any(|row| captured(row) && row.cut == judged.cut)
                });
                captured_ahead(place) && captured(row) && free
            };
            let copy = |row: &'r Row| {
                if published(row) {
                    refuses(row).then(|| (row, refused(log, row, log.domain(row))))
                } else {
                    let used =
                        names_label(row, label[0].key(), label[0].label) && opened(at(row), place);
                    (used || lifted(row)).then(|| (row, unrecorded(row)))
                }
            };
            let copies: Vec<(&Row, Row)> = rows.iter().copied().filter_map(copy).collect();
            let restored = |later: &Row| {
                rows.iter().any(|restore| {
                    restore.kind == ActionKind::Restore
                        && restore.records_event()
                        && named(restore)
                        && opened(place, at(restore))
                        && opened(at(restore), at(later))
                })
            };
            // For an omission alone a later attempt counts where the
            // judged cut, as it was activated, captured the label behind
            // the attempt, and no invalidation that could remove the
            // attempt's version stands behind it or overlaps it.
            let qualifies = |attempt: &Row| {
                let Some(judged) = omitted else {
                    return true;
                };
                let Some(cut) = judged.cut else {
                    return false;
                };
                let start = at(attempt);
                let holds = (captured_in(rows, judged, cut).into_iter()).any(|row| {
                    let capture = at(row);
                    named(row)
                        && (start.0 < capture.0
                            || (start.0 == capture.0 && start.1.0 < capture.1.0))
                });
                let removes = rows.iter().any(|row| {
                    row.kind == ActionKind::Invalidate
                        && row.key() == attempt.key()
                        && !row.evidence.is_recovery()
                        && (row.outcome == Some(Outcome::Acknowledged) || row.pending_effect())
                        && row
                            .covers
                            .is_none_or(|cover| cover.contains(attempt.version))
                        && !ahead(at(row), start)
                });
                holds && !removes
            };
            let later = copied(rows, &copies, |rows| {
                let rows: Vec<&Row> = (rows.iter().copied())
                    .filter(|row| !row.evidence.is_recovery())
                    .collect();
                let rows = rows.as_slice();
                (publications(rows, log, label[0]).into_iter())
                    .find(|&(row, segment)| {
                        Some(segment) < from_cut
                            && sampled_in(rows, log, row, segment)
                            && !refuses(row)
                            && !ahead(at(row), place)
                            && !restored(row)
                            && (!behind || other || captured_behind(at(row)))
                            && qualifies(row)
                    })
                    .map(|(row, _)| row.op)
            });
            let captured = (rows.iter())
                .find(|row| row.kind == ActionKind::Captured && row.records_event() && named(row))
                .map(|row| row.op);
            let Some(later) = later else {
                continue;
            };
            let named = captured.unwrap_or(later);
            let covers: Vec<(&Row, Row)> = (rows.iter().copied())
                .filter(|row| forced_out(row))
                .map(|row| (row, unrecorded(row)))
                .collect();
            let without: Option<Vec<(&Row, Row)>> =
                (!covers.is_empty()).then(|| copies.iter().cloned().chain(covers).collect());
            readings.push((copies, named));
            readings.extend(without.map(|without| (without, named)));
        }
    }
    readings
}

/// The capture of an entry for which a restore leaves open whether an
/// eviction or a notice of its label was undone: the restore stands behind
/// the end and may have brought another publication, or it is of the end's
/// own tenure and overlaps the end. The end counts for the entry as the rows
/// stand, and is undone in the other reading ([`undone`]). The first such
/// entry of any activation's cut.
fn restored_in_doubt(rows: &[&Row], log: &ActivationLog) -> Option<OpId> {
    log.activations().iter().find_map(|activation| {
        let entries = captured_in(rows, activation, activation.cut?);
        let doubted = |entry: &&Row| {
            let undone = |end: &Row, whatever: bool| {
                undone((rows, rows), whatever, log, activation, entry, end)
            };
            rows.iter().any(|end| {
                ended_below(rows, log, activation, entry, end)
                    && undone(end, true)
                    && !undone(end, false)
            })
        };
        entries.into_iter().find(doubted).map(|entry| entry.op)
    })
}

/// [`judge_retention`] in one reading of `rows`, in which `whatever` says
/// how a restore behind an end is read ([`undone`]).
fn judge_as_read(
    rows: &[&Row],
    whatever: bool,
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
        let owed = if drops.iter().any(|(dropper, _)| dropper.at == activation.at) {
            Vec::new()
        } else {
            classes(rows, log, activation, (cut, whatever), &mut *search, &bound)
        };
        judge_cut(
            rows,
            log,
            activation,
            &owed,
            activations,
            &mut *search,
            &bound,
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
    let whole_volume = |row: &Row| row.damaged_unit.is_none();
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

/// Whether `row`, a row of the activated tenure among `live` that records
/// its event, may be the recovery's refusal of the entry it names: a logical
/// eviction in a tenure that restored nothing from the cut, or one that some
/// legal order places ahead of the response at `first_restore` of the
/// tenure's first restore from it. An eviction that overlaps the restore has
/// such an order unless other rows of its key hold it behind, as a fill does
/// that stays current past the restore: the key model evicts no label while
/// a fill is current.
/// The order lands each row of `beside` as its copy. A live-only entry is
/// read beside the witnessed publication that its cut captured, since an end
/// by eviction can otherwise stand there to report a cover of another
/// publication of the label.
fn refuses_at_recovery(
    live: &[&Row],
    log: &ActivationLog,
    row: &Row,
    first_restore: Option<Ordinal>,
    beside: &[(&Row, Row)],
    search: KeySearch<'_>,
) -> Result<bool, Inconclusive> {
    let Some(first) = first_restore.filter(|_| row.is_logical_eviction()) else {
        return Ok(row.is_logical_eviction());
    };
    let (invoked, ended) = row.interval();
    if invoked > first.0 || ended <= first.0 {
        return Ok(invoked <= first.0);
    }
    let mut ahead = row.clone();
    ahead.responded = Some(first);
    lands_together(live, log, &[beside, &[(row, ahead)]].concat(), search)
}

/// Judges `owed`, what `activation`'s tenure owes each entry its cut
/// captured ([`classes`]), against the tenure's rows. Each entry of the
/// retained set is restored from the cut, or its loss is accounted to damage
/// ([`damages`]), and no restore names an entry the cut never captured. No
/// row of the tenure shows a live-only entry ([`Owed::Omission`],
/// [`judge_live_only`]). A cut that captured one key and label more than
/// once holds one entry: it is live-only where each of its captures is,
/// and its latest capture bounds what the cut can hold ([`held`]).
///
/// What excuses the missing restore of a retained entry, damage here,
/// supplies no use of its label ([`unsupplied_use`]). Where the tenure
/// restores such an entry nowhere and names its label beside a publication
/// with the witness behind the capture in the capture's own tenure, which
/// no load holds, the reason in `bound` is [`Inconclusive::Republished`] at
/// the capture unless a search has left one there.
fn judge_cut(
    rows: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    owed: &[(&Row, Owed)],
    activations: &mut Activations,
    search: KeySearch<'_>,
    bound: &std::cell::Cell<Option<Inconclusive>>,
) -> Result<(), Violation> {
    let tenure = activation.tenure;
    let of_class = |class: Owed| {
        (owed.iter()).filter_map(move |&(entry, owed)| (owed == class).then_some(entry))
    };
    let in_tenure = |kind: ActionKind| {
        rows.iter()
            .copied()
            .filter(move |row| row.kind == kind && row.records_event() && log.tag(row) == tenure)
    };
    let restores: Vec<&Row> = in_tenure(ActionKind::Restore)
        .filter(|row| row.cut == activation.cut)
        .collect();
    let first_restore = first_restore(rows, log, activation);
    let refused = refusals(rows, log, activation);
    let live: Vec<&Row> = rows
        .iter()
        .copied()
        .filter(|row| !row.evidence.is_recovery())
        .collect();
    for entry in of_class(Owed::Restore) {
        let named = |row: &&Row| row.key() == entry.key() && row.label == entry.label;
        let damaged = damaged_before_serving(rows, log, activation, entry.responded, |row| {
            row.damaged_unit.is_none() || damages(rows, log, activation, &refused, row, entry)
        });
        if !restores.iter().any(named) && !damaged {
            // The entry is lost either way, so a search that stops leaves
            // the eviction as one that may stand ahead of the restore.
            let stale = in_tenure(ActionKind::Evict)
                .chain(in_tenure(ActionKind::VisibilityEnded))
                .filter(named)
                .any(|row| {
                    refuses_at_recovery(&live, log, row, first_restore, &[], &mut *search)
                        .unwrap_or(true)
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
        // Damage excuses the omission and supplies no use of the label.
        if bound.get().is_none()
            && unsupplied_use(&live, log, activation, entry, first_restore, &mut *search).is_some()
        {
            bound.set(Some(Inconclusive::Republished { op: entry.op }));
        }
        activations.activate(Obligation::Restart);
    }
    if let Some(restore) = restores.iter().find(|restore| {
        !owed
            .iter()
            .any(|(entry, _)| entry.key() == restore.key() && entry.label == restore.label)
    }) {
        return Err(fail(
            restore.op,
            rule!("a recovery restored an entry its cut never captured"),
        ));
    }
    // Every restore left names an entry the cut captured.
    let restores = (&restores[..], first_restore);
    judge_live_only(&live, log, activation, owed, restores, search, bound)
}

/// Fails the first row that shows a live-only entry of `activation`'s cut,
/// among the entries of `owed`: a restore of one among `restores`, the
/// tenure's restores from the cut, then a use of one in the tenure.
/// `first_restore` places the tenure's first restore of any key from the cut
/// ([`first_restore`]).
///
/// A use of an entry's key and label shows that the tenure held the entry: a
/// hit, an expired lookup, a recorded expiry, or a visibility end or a
/// logical eviction that is no refusal of the entry at recovery
/// ([`refuses_at_recovery`]) in any order that lands a witnessed publication
/// of the cut ([`held`]). A visibility end of any cause is no use where
/// it reports what took the label out before it. The key search says whether
/// one legal order lands such a publication and holds ahead of every end of
/// the entry a refusal, or an invalidation that covers that publication,
/// below the tenure or in it. The refusal has to take the label out itself,
/// so an end by eviction that a current fill leaves to report excuses no
/// other end, and a cover has to stand ahead of it too. The ends join the
/// order one at a time as `live` lists them, so the use is the first end that
/// no order excuses beside those listed ahead of it. A search that
/// stops without an answer lets the end stand, and `bound` keeps its reason
/// where the entry is live-only. The orders that excuse another captured
/// label are the joint order's to land, and its own search decides them.
/// An eviction that is read as a refusal, by an answer or behind a stop,
/// stands ahead of the first restore in each of those orders, one with a
/// cover among them: behind the restore it selected a member, which no
/// cover excuses.
///
/// The use stands where a publication of the key and label that takes hold
/// in the tenure can explain it, or where no such one is
/// found and a search stops without an answer, whose reason `bound` keeps.
///
/// What explains two labels of one key has to hold in one legal order
/// ([`holds_one_of_each`]). A label counts where it is live-only and used,
/// and where the tenure restored it: the restore stands on a publication
/// without the witness that the cut can hold ([`held`]). An attempt behind
/// the capture explains no restore, since the capture shows that the label
/// had landed. Beside an acknowledged publication that the cut cannot hold,
/// a restored label counts for nothing, since that one alone lands; beside
/// a witnessed publication that the cut can hold, its key is undecided
/// ([`Owed::Undecided`]) and none of its labels counts. Another
/// captured label that the tenure uses with no restore counts as a restored
/// one does, and a publication of the tenure explains its use as well. Where
/// its rows in the tenure are refusals and excused ends alone, an order that
/// excuses them explains it too: its witnessed publication may be the cut's,
/// and the label is then live-only. A
/// live-only label counts as well where every one of its ends in the tenure
/// is excused. An order that excuses them, a witnessed publication of the
/// cut beside the refusal or the cover, or one that lands a publication of
/// the tenure, which the ends then select, has to hold beside what explains
/// the other label. A label publishes once, so no order holds both. A label
/// that the tenure uses is explained by a publication of the tenure alone:
/// behind an excused end no legal order holds a use of the label in the same
/// tenure. Where every choice of the explanations fails, the later of
/// the two labels' first rows shows a live-only entry. A label that the cut
/// did not capture, and one that no row of the tenure uses, restores or
/// ends, constrains nothing. The oracle's domain holds a key to
/// `MAX_LABELS_PER_KEY` labels, so a pair is every credited label of a key.
fn judge_live_only(
    live: &[&Row],
    log: &ActivationLog,
    activation: &Activation,
    owed: &[(&Row, Owed)],
    (restores, first_restore): (&[&Row], Option<Ordinal>),
    search: KeySearch<'_>,
    bound: &std::cell::Cell<Option<Inconclusive>>,
) -> Result<(), Violation> {
    let alike = |a: &Row, b: &Row| a.key() == b.key() && a.label == b.label;
    // An undecided entry is none that the rows of the tenure are read for,
    // but for the restore of one that a restore condemns by itself.
    let open = |class: Owed| matches!(class, Owed::Undecided | Owed::NoRestore);
    let condemned: Vec<&Row> = (owed.iter())
        .filter_map(|&(entry, class)| (class == Owed::NoRestore).then_some(entry))
        .collect();
    let decided: Vec<(&Row, Owed)> = (owed.iter().copied())
        .filter(|&(_, class)| !open(class))
        .collect();
    let owed = &decided[..];
    let mut live_only: Vec<&Row> = Vec::new();
    for &(entry, class) in owed {
        let covered = owed.iter().any(|&(other, class)| {
            alike(other, entry) && (class != Owed::Omission || entry.responded < other.responded)
        });
        if class == Owed::Omission && !covered && !live_only.iter().any(|known| alike(known, entry))
        {
            live_only.push(entry);
        }
    }
    let tenure = activation.tenure;
    let shown = |row: &Row| fail(row.op, rule!("a recovery restored a live-only entry"));
    let names = |row: &Row, entry: &Row| {
        row.acquired_key() == entry.key() && row.label == entry.label && log.tag(row) == tenure
    };
    let restored =
        |restore: &&&Row| (live_only.iter().chain(&condemned)).any(|entry| names(restore, entry));
    if let Some(restore) = restores.iter().find(restored) {
        return Err(shown(restore));
    }
    // The witnessed publications that the cut of `entry` can hold, each
    // landed.
    let witnessed = |entry: &Row| -> Vec<(&Row, Row)> {
        (publications(live, log, entry).into_iter())
            .filter(|&(row, segment)| {
                row.provider.is_some() && held(live, log, entry, row, segment)
            })
            .filter_map(|(row, _)| Some((row, landed(live, log, row)?)))
            .collect()
    };
    // The other captured labels that a witnessed publication of the cut can
    // stand for. Where it stands, the label is live-only, so its refusals and
    // its ends in the tenure are read as a live-only label's are. The joint
    // question alone reads them. It takes no excusing order for a label that
    // the tenure restores, and it asks nothing where no row of the tenure
    // names another captured label of the key, so those labels are left out
    // and no search is asked for them.
    let mut either: Vec<&Row> = Vec::new();
    for &(entry, _) in owed {
        let restored = restores.iter().any(|restore| names(restore, entry));
        let paired = owed.iter().any(|&(other, _)| {
            other.key() == entry.key()
                && other.label != entry.label
                && live
                    .iter()
                    .any(|row| names(row, other) && names_label(row, other.key(), other.label))
        });
        if restored || !paired {
            continue;
        }
        let captures = owed.iter().map(|&(other, _)| other);
        let latest = (captures.filter(|other| alike(other, entry))).max_by_key(|e| e.responded);
        let latest = latest.is_some_and(|latest| std::ptr::eq(latest, entry));
        let known = (live_only.iter().chain(&either)).any(|known| alike(known, entry));
        if latest && !known && !witnessed(entry).is_empty() {
            either.push(entry);
        }
    }
    let mut refusals: Vec<&Row> = Vec::new();
    for &row in live.iter().filter(|row| row.records_event()) {
        let named = live_only
            .iter()
            .chain(&either)
            .find(|entry| names(row, entry));
        let Some(&entry) = named else {
            continue;
        };
        let origins = witnessed(entry);
        let refuses = any_held(origins.iter().map(|origin| {
            let beside = std::slice::from_ref(origin);
            refuses_at_recovery(live, log, row, first_restore, beside, &mut *search)
        }));
        // A stop is the verdict's reason for a live-only entry. For another
        // captured label the row is read as a refusal, and the joint order
        // holds an eviction at that place, ahead of the first restore, so
        // its own search lands the orders or stops.
        let binds = live_only.iter().any(|known| std::ptr::eq(*known, entry));
        let refuses = refuses.unwrap_or_else(|reason| {
            if binds {
                bound.set(Some(reason));
            }
            true
        });
        refusals.extend(refuses.then_some(row));
    }
    let refusal = |row: &Row| refusals.iter().any(|&known| std::ptr::eq(known, row));
    // The recovery's refusal `row` as the eviction that it is read as. An
    // end by eviction that can only report takes nothing out, so the
    // refusal is the eviction itself, ahead of the tenure's first restore.
    let as_eviction = |row: &Row| {
        let mut removal = row.clone();
        (removal.kind, removal.cause) = (ActionKind::Evict, None);
        removal.responded = row.responded.min(first_restore.or(row.responded));
        removal
    };
    // The orders that each land a witnessed publication of the cut beside
    // what took `entry` out ahead of all its ends in the tenure, the first of
    // which responds at `closed`.
    let excuses = |closed: Option<Ordinal>, entry: &Row| {
        let mut orders: Vec<Explanation<'_>> = Vec::new();
        for (published, origin) in witnessed(entry) {
            for &row in live {
                let removals = if row.kind == ActionKind::Invalidate && row.key() == entry.key() {
                    let covers = |rows: &[&Row], landed: &Row| {
                        invalidated(rows, row, landed, tenure, closed, log)
                    };
                    let segments = landing(live, log, published, covers).unwrap_or_default();
                    // A cover of the tenure was invoked ahead of that
                    // response, and here it ends no later. Each of the ends
                    // can then follow it: a row that real time places behind
                    // one of them stands behind the cover too.
                    let taken = |segment| {
                        let mut cover = taken_hold(live, log, row, segment)?;
                        if segment == tenure && closed.is_some() {
                            cover.responded = cover.responded.min(closed);
                        }
                        Some(cover)
                    };
                    segments.into_iter().filter_map(taken).collect()
                } else if names(row, entry) && refusal(row) {
                    // It selects a resident label, so every end follows it.
                    vec![as_eviction(row)]
                } else {
                    Vec::new()
                };
                for removal in removals {
                    let anywhere = row.covers.is_some()
                        || log.tag(&removal) > log.tag(&origin)
                        || origin.interval().1 < removal.interval().0;
                    let placed = if anywhere {
                        vec![(origin.clone(), removal)]
                    } else {
                        ahead_of(live, log, &origin, &removal)
                    };
                    let order = |(origin, removal)| vec![(published, origin), (row, removal)];
                    orders.extend(placed.into_iter().map(order));
                }
            }
        }
        orders
    };
    // For each entry, the place of its first use, or the place of its first
    // end or refusal with the orders that excuse them all.
    let mut used: Vec<Option<usize>> = Vec::new();
    let mut excused: Vec<Option<(usize, Vec<Explanation<'_>>)>> = Vec::new();
    for &entry in live_only.iter().chain(&either) {
        // One order has to excuse the ends by eviction that count as
        // refusals, and every other end from its own row on.
        let refused = (refusals.iter())
            .filter(|row| row.kind == ActionKind::VisibilityEnded && names(row, entry));
        let mut closed = refused.filter_map(|end| end.responded).min();
        let (mut first, mut at, mut orders) = (None, None, None);
        for (place, &row) in live.iter().enumerate() {
            let named = names(row, entry) && names_label(row, entry.key(), entry.label);
            if !named || row.kind == ActionKind::Restore {
                continue;
            }
            let end = row.kind == ActionKind::VisibilityEnded;
            if refusal(row) || end {
                first = first.or(Some(place));
            }
            if refusal(row) {
                continue;
            }
            if end {
                closed = [closed, row.responded].into_iter().flatten().min();
                let asked = excuses(closed, entry);
                let reported = any_held(
                    (asked.iter()).map(|order| lands_together(live, log, order, &mut *search)),
                );
                orders = Some(asked);
                let binds = live_only.iter().any(|known| std::ptr::eq(*known, entry));
                if reported.unwrap_or_else(|reason| {
                    if binds {
                        bound.set(Some(reason));
                    }
                    true
                }) {
                    continue;
                }
            }
            at = Some(place);
            break;
        }
        used.push(at);
        // An eviction that is read as a refusal selected the label ahead of
        // the first restore, whether the scan's search placed it there or
        // stopped. So it stands there in every order that explains the label
        // by a publication of the cut, one with a cover among them, and an
        // order in which it cannot stand holds nothing.
        let excusing = || {
            let evictions =
                (refusals.iter()).filter(|row| row.kind == ActionKind::Evict && names(row, entry));
            let ahead: Explanation<'_> = evictions.map(|&row| (row, as_eviction(row))).collect();
            let orders = orders.unwrap_or_else(|| excuses(closed, entry));
            let held = orders.iter().filter_map(|order| joined(order, &ahead));
            held.collect::<Vec<_>>()
        };
        excused.push(
            first
                .filter(|_| at.is_none())
                .map(|place| (place, excusing())),
        );
    }
    let mut standing = excused.split_off(live_only.len());
    let mut lands =
        |labels: &[&[Explanation<'_>]]| holds_one_of_each(live, log, labels, &mut *search);
    let mut credited: Vec<Credited<'_>> = Vec::new();
    let mut shows: Vec<usize> = Vec::new();
    for ((&entry, at), excused) in live_only.iter().zip(used).zip(excused) {
        let publications = publications(live, log, entry).into_iter();
        let of_tenure = publications.filter(|&(_, segment)| segment == tenure);
        let by: Vec<&Row> = of_tenure.map(|(row, _)| row).collect();
        let mut by = landings_of(live, log, &by);
        if let Some((at, orders)) = excused {
            by.extend(orders);
            credited.push(Credited {
                at,
                entry,
                by,
                alone: true,
            });
            continue;
        }
        let Some(at) = at else {
            continue;
        };
        match lands(&[&by]) {
            Ok(true) => {}
            Ok(false) => shows.push(at),
            Err(reason) => bound.set(Some(reason)),
        }
        credited.push(Credited {
            at,
            entry,
            by,
            alone: false,
        });
    }
    // The restores come first, so that a restored label stands at its
    // restore. A label that the tenure uses with no restore stands on a
    // publication of the tenure as well.
    for restored in [true, false] {
        for (at, &row) in live.iter().enumerate() {
            let named = |entry: &Row| row.acquired_key() == entry.key() && row.label == entry.label;
            let counts = if restored {
                restores.iter().any(|restore| std::ptr::eq(*restore, row))
            } else {
                log.tag(row) == tenure && names_label(row, row.acquired_key(), row.label)
            };
            if !counts || credited.iter().any(|known| named(known.entry)) {
                continue;
            }
            let captures = owed.iter().map(|&(entry, _)| entry);
            let latest = (captures.filter(|entry| named(entry))).max_by_key(|e| e.responded);
            let Some(entry) = latest else {
                continue;
            };
            let origins = reading(live, log, entry, &[]);
            if origins.republished() {
                continue;
            }
            let candidates = origins.candidates.into_iter().map(|(row, _)| row);
            let mut by: Vec<&Row> = candidates.filter(|row| row.provider.is_none()).collect();
            if !restored {
                let own = publications(live, log, entry).into_iter();
                let own = own.filter(|&(_, segment)| segment == tenure);
                by.extend(own.map(|(row, _)| row));
            }
            let mut by = landings_of(live, log, &by);
            // Where every row of the tenure that names the label is a
            // refusal or an excused end, the witnessed publication may stand.
            let place = either.iter().position(|known| std::ptr::eq(*known, entry));
            if let Some((_, orders)) = place.and_then(|place| standing[place].take()) {
                by.extend(orders);
            }
            credited.push(Credited {
                at,
                entry,
                by,
                alone: true,
            });
        }
    }
    let mut apart = |pair: [&Credited<'_>; 2]| {
        let together = lands(&[&pair[0].by, &pair[1].by]);
        if together == Ok(true) {
            return Ok(false);
        }
        // A label that is not live-only and whose publications land in no
        // order of these rows stands on another reading of them, which
        // [`owed`] took. A label whose ends a stopped search excused has no
        // order of its own either.
        for label in pair.iter().filter(|label| label.alone) {
            if !lands(&[&label.by])? {
                return Ok(false);
            }
        }
        together.map(|together| !together)
    };
    for (at, later) in credited.iter().enumerate() {
        for earlier in &credited[..at] {
            if later.entry.key() != earlier.entry.key() {
                continue;
            }
            match apart([later, earlier]) {
                Ok(true) => shows.push(later.at.max(earlier.at)),
                Ok(false) => {}
                Err(reason) => bound.set(Some(reason)),
            }
        }
    }
    (shows.into_iter().min()).map_or(Ok(()), |at| Err(shown(live[at])))
}

/// One label of the captured entries that one legal order has to explain in
/// the activated tenure beside each other label of its key
/// ([`judge_live_only`]).
struct Credited<'r> {
    /// The place of the first row that shows the label there, or of its first
    /// end or refusal where every one of them is excused.
    at: usize,
    entry: &'r Row,
    /// What can explain it: a publication of the tenure for a used live-only
    /// label, one without the witness that the cut can hold for a restored
    /// one, and either of the two for another captured label that the tenure
    /// uses, beside the orders that excuse it where its rows are refusals and
    /// excused ends alone. A label whose ends are all excused stands on a
    /// publication of the tenure, or on a witnessed publication of the cut
    /// beside the refusal or the cover that took the label out.
    by: Vec<Explanation<'r>>,
    /// Whether the label counts beside another only where one of its
    /// explanations lands by itself, as every label but a used live-only one
    /// does.
    alone: bool,
}
