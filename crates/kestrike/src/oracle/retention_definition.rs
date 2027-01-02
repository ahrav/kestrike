//! A second judge of one key across host loss, written apart from the
//! [retention check](super::retention) so that the two can disagree. It calls
//! nothing of that check, of the key model, of the search or of the candidates,
//! and no change may make it do so.
//!
//! [`definition`] lists the legal orders of one key's operations by one plain
//! recursion: each step takes an operation that no unplaced one has to precede.
//! One operation precedes another where its tenure is the earlier one and, in
//! one tenure, where it ended before the other began or read an earlier second
//! of the tenure's clock. An operation of unknown outcome is tried landed and
//! refused. There is no memo, no early end and no bound, so a history of more
//! than a few overlapping operations is out of its reach.
//!
//! The rules of an order, beside those of the key model:
//!
//! - A label lands once in a history, in whichever tenure. A removal or a cover
//!   of its entry does not free it.
//! - An attempt of unknown outcome does not land behind a capture row of its
//!   label that records its event, whatever holds it there: its invocation, a
//!   clock sample or another row. The rule on dropped cuts and the key search read
//!   no capture. The capture counts into whichever cut it is recorded, also one
//!   that no activation names, and it bars no acknowledged publication.
//! - A publication whose clock read unavailable does not land, and breaks a rule of
//!   the key model where it is acknowledged. An unanswered invalidation of that
//!   kind covers nothing. An acknowledged one needs no sample and takes hold.
//! - An interval of versions covers version 0 of its key as well, whatever numbers it
//!   holds: no interval spares a publication of version 0. One of no version is no such
//!   publication, and no interval covers it.
//! - Whether an acknowledged interval without the number 0 had a load leave out an entry at
//!   version 0, no row says: the load can have lost it. Where the history stands only if one
//!   did, the word is [`NOT_KNOWN`]. Such an interval counts where it went to a tenure below,
//!   and not behind this one's first miss of the key,
//!   or to this one ahead of its activation. An unanswered one counts for no omission of
//!   version 0. An exclusion that names no frozen identity says that a page holds the cover,
//!   and then the omission is right.
//! - A capture row alone fails no history. So the pass of
//!   `A1 B2w? 0<B T<0 B3? 1<B T<1`, in the [notation](super::retention_notation),
//!   is of the second takeover's omission alone and says nothing in the first
//!   one's favor.
//! - A capture shows that its label landed and no more. An end or a cover of the
//!   entry, acknowledged or not, may stand ahead of it, since the pass that writes
//!   the capture read the entry's table row earlier. Such an end takes nothing out
//!   of the cut, and such a cover takes the entry out.
//! - A captured entry whose label landed below the activated tenure without the
//!   provider witness is owed a restore, unless an effect took it out: a landing
//!   of the key's other label behind it, below that tenure; an end of the label
//!   behind the capture and ahead of the activation that no later restore undid;
//!   a cover of it below that tenure; or a cover of it in that tenure by an
//!   invalidation that nobody answered and that went out ahead of the tenure's first miss
//!   of the key, or by one that the tenure acknowledged and
//!   that went out ahead of the activation. The activation is recorded behind the end
//!   of the tenure's load. So an acknowledged one that went out behind it took away
//!   nothing that the load had left out, and its answer, wherever it stands, says
//!   nothing of that. Each attempt is asked by itself. It still covers the entry
//!   for every later operation and for every later activation.
//! - A capture is bound to the landing that stands at its place: an acknowledgment
//!   behind it is no origin of it. An entry that no order explains so is owed a
//!   restore as well, since the cut holds it, and no effect takes it out.
//!   `A1? 0<A A2w T<0` loses it at the capture, and `A1? 0<A x1 A5 T<0 rA` passes,
//!   since the restore gives it. Such a history breaks the recorder's rule below,
//!   so its pass shows nothing.
//! - A landing with the witness is live-only: the tenure leaves the entry out,
//!   and a restore, a hit, an expired lookup or an end of the label there fails.
//!   A logical eviction ahead of the tenure's first restore from its cut is the
//!   recovery's refusal of the entry and no use of it.
//! - Each capture row of a cut is an obligation of its own: an end or damage behind
//!   one capture takes nothing from a later one, and a cover takes the entry out for
//!   each. Of two that are lost the earlier names the failure.
//! - Damage excuses an entry that is owed, up to the activated tenure's first
//!   lookup that got a reply, whatever the reply says. A lookup that timed out, was
//!   cancelled or was dropped got none.
//!
//! A history passes where one order breaks no rule and where, for each landing
//! without the witness under which an order loses an entry and breaks nothing
//! else, some order with that landing breaks no rule: the cut may hold that
//! landing, so the omission has to be right for it too.
//!
//! What a recorder has to keep: in every tenure, an upload that can take hold
//! behind a removal or a cover of the same content, whether or not a row records
//! it, carries a label and bytes of its own, since a recorder cannot see each
//! eviction. A history that breaks this can fail wrongly and can pass wrongly.
//! `A1w? (1A3?@5 0<A m@3 )1 1<A T<1 rA` fails wrongly where the first entry was
//! evicted with no row and the second upload landed; with a label of its own for
//! that upload it passes. `A1 B2w? 0<B T<0 B3? 1<B T<1` passes wrongly where B at
//! version 3 did land. A label that is acknowledged behind its own capture breaks
//! the rule as well: the failure then names the capture, though the product lost
//! nothing. Such a failure alone is no ground to change product code. With two
//! labels a key at the most, a key with more than one such upload leaves the
//! oracle's domain. Two controls of the takeover histories' failed tail send one
//! label in several tenures under a planted fault: the one with a successor that
//! serves the covered version, which fails by a rule of the key model, and the
//! one with an unrecorded successor, which reads no verdict.
//!
//! Two keys are judged apart, each by a legal order of its own rows, so one restore
//! may stand at two places in the orders of two keys.
//! `A1w C2 0<A 0<C T<0 eC (1rC hC eA )1` passes for each: A's order has the eviction
//! of A ahead of the restore, and C's has the restore ahead of the hit, which
//! answered ahead of that eviction. No one order holds both.
//!
//! # A cut that a tenure gave up, and a load that refused
//!
//! The rules follow the sentences of the [retention check's](super::retention)
//! documentation under "Starts, drops and damage", and the code quotes each one where it
//! follows it.
//!
//! - A drop counts where the tenure's own row names its cut with a load cause that
//!   counts, ahead of the next activation, and the tenure used the cut by no row. Such
//!   an activation owes nothing.
//! - Above that tenure a hit of a label that the cut had captured stands only behind a
//!   landing of it in the hit's tenure, or behind a restore there. The cut that the
//!   restore names has to hold a capture of the label that was answered ahead of the
//!   drop, or that a tenure above the drop recorded while it held the label so. Each
//!   counted drop asks it, and one capture has to answer all of them, since a restore
//!   reads one.
//! - An end or an expired lookup of such a label that no row gave its tenure fails
//!   nothing. The orders with the fewest of them decide.
//! - A later activation of the cut fails. A start from no cut, or from one that no row
//!   recorded, fails behind a capture, unless damage of the whole volume admits it or,
//!   for a start from no cut, a counted drop of the latest named cut does.
//! - Damage on the unit that a refused load names excuses each member of that
//!   activation, behind the member's capture and ahead of each refusal row, while the
//!   tenure made no use of the cut.
//!
//! [`judged`] sets a forbidden start beside the keys' orders, and [`memberships`] says
//! which captures an activation has to restore.
//!
//! Outside this judge: a delivery, so it knows no damage that a whole read retires; a
//! fact row but for that one exclusion, each of which it takes as evidence of the load; a
//! close, a slot's release and rows of several clients.

use super::action::ActionKind;
use super::coverage::Cover;
use super::evidence::DurableFact;
use super::ids::{ClockSample, CutId, KeyId, Label, OpId, Tenure};
use super::outcome::{LoadCause, NoInformation, Outcome, VisibilityCause};
use super::row::Row;
use super::tenure::Place;

pub(super) const LOST: &str = "a retained entry outside every damage set was lost on host loss";
pub(super) const STALE: &str = "a recovery-time stale refusal stood in for a recorded eviction";
pub(super) const LIVE_ONLY: &str = "a recovery restored a live-only entry";
pub(super) const UNCAPTURED: &str = "a recovery restored an entry its cut never captured";
const UNNAMED: &str = "a recorded restore from a checkpoint the store did not name";
const UNPUBLISHED_RESTORE: &str = "a recorded restore of a version never published";
pub(super) const COVERED_RESTORE: &str = "a recorded restore of a covered version";
pub(super) const UNPUBLISHED_HIT: &str = "a hit of a version no linearized fill published";
const LATER_HIT: &str = "a tenure served a version only a later tenure published";
pub(super) const COVERED_HIT: &str = "a hit of a version an acknowledged invalidation covered";
pub(super) const REMOVED_HIT: &str =
    "a hit after a recorded removal of its label in the same tenure";
const LATE_HIT: &str = "a hit at or past the deadline";
const NOT_LAPSED: &str = "Expired without a published label past its deadline";
const UNPUBLISHED_END: &str = "a removal of a label the key never held";
pub(super) const COVERED_END: &str = "a removal selected a label an invalidation covered";
const SECOND_END: &str = "a removal selected a label already removed";
const FILL_CURRENT: &str = "an eviction while a fill is current";
const EARLY_EXPIRY: &str = "expiry removed a label before its deadline";
pub(super) const EARLY_END: &str = "a visibility end by expiry before the deadline";
pub(super) const UNSAMPLED: &str = "a publication acknowledged without a clock sample";
pub(super) const REVOKED: &str = "a fill revoked by an invalidation or a tenure change published";
const UNFILLED: &str = "a publication without an acknowledged fill";
const TWICE: &str = "a publication label was published twice";
pub(super) const LATE_PUBLICATION: &str = "a publication at or past its deadline";
pub(super) const REVIVED: &str = "a recovery-safe exclusion was revived after restart";
pub(super) const UNRECORDED_CUT: &str = "host loss activated a cut no capture recorded";
pub(super) const COLD_START: &str = "host loss replaced a retained cut with a cold start";
/// No rule: nobody can tell whether the history loses the captured entry that the fault
/// names ([`State::open`]).
pub(super) const NOT_KNOWN: &str = "not known";
/// No order places every row: the rows order themselves in a circle, as where a
/// lookup that answered ahead of another read a later second of one clock.
pub(super) const NO_ORDER: &str = "no legal order of the key's operations";

/// A rule that an order breaks at the row of `op` and `kind`, since a fill and its
/// publication are rows of one operation. `at` places it: the ordinal at which
/// the history shows it, the activation's for a lost entry, then the number of
/// the check among the operation's own, then a lost entry's capture. `own` holds
/// for a rule of the key model, which says nothing of a recovery. `lost` names
/// the label of a lost entry and the attempt that landed it in the order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Fault {
    pub(super) text: &'static str,
    pub(super) op: OpId,
    pub(super) kind: ActionKind,
    own: bool,
    at: (u32, u8, u32),
    lost: Option<(Label, Option<usize>)>,
}

/// A rule that one operation breaks, with the number of the check among its own.
type Broken = Option<(&'static str, u8)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    Fill,
    Publication,
    Invalidation,
    Lookup,
    End,
    Restore,
    /// A restore of another key, which can be a tenure's first.
    Resumption,
    Capture,
    /// The instant at which the tenure of this number was activated, beside the
    /// operations of an earlier one.
    Activation(usize),
    /// A row that reads the clock and changes nothing of this key.
    Sample,
}

/// One operation, with the first and the last tenure that it may take effect in
/// and the ordinals between which it does.
struct Unit<'r> {
    row: &'r Row,
    what: What,
    tenures: (usize, usize),
    from: u32,
    to: u32,
}

/// A capture of the cut of activation `by`, ahead of it: of one label, on a row
/// unit and a payload unit. Each capture row is one.
struct Held {
    by: usize,
    label: Label,
    units: Option<(u32, u32)>,
    op: OpId,
    at: u32,
}

struct Started {
    at: u32,
    tenure: Tenure,
    cut: Option<CutId>,
    op: OpId,
}

/// A drop that counts: the tenure of number `by`, started from a cut, gave the cut up at
/// ordinal `at`, and `labels` are those that the cut had captured by then.
struct GivenUp {
    by: usize,
    at: u32,
    labels: Vec<Label>,
}

#[derive(Clone)]
struct Landing {
    label: Label,
    attempt: usize,
    version: Option<u64>,
    deadline: Option<u64>,
    tenure: usize,
    witness: bool,
}

/// What the operations placed so far leave.
#[derive(Clone, Default)]
struct State {
    tenure: usize,
    second: u64,
    /// Each fill of this tenure whose publication has not answered, with the
    /// covers that revoked it: one of no named version revokes it outright.
    fills: Vec<(OpId, Label, Vec<Cover>)>,
    /// In the order in which they took hold.
    landings: Vec<Landing>,
    covers: Vec<Cover>,
    covered: Vec<Label>,
    /// The labels that ended in this tenure and that it has not restored since.
    gone: Vec<Label>,
    /// The labels whose capture is placed.
    seen: Vec<Label>,
    /// The held captures that are placed, each by its number with the landing that
    /// stood at it, and the numbers of those whose label ended behind it.
    captured: Vec<(usize, Option<usize>)>,
    ended: Vec<usize>,
    /// The later activations whose instant this tenure has passed.
    passed: Vec<usize>,
    restored: Vec<Label>,
    resumed: bool,
    refused: Vec<Label>,
    /// The labels that this tenure may leave out: those that an invalidation which holds
    /// their version by its number had covered at its start,
    /// and those that such a one covered since which it acknowledged to a request of
    /// before its activation, or which nobody answered and which went out ahead of the
    /// tenure's first miss of the key.
    accounted: Vec<Label>,
    /// The labels that an unanswered invalidation covered which went out behind that miss. It
    /// excuses no loss, and where damage does, the entry is no member in this order.
    late: Vec<Label>,
    /// What this tenure has to restore: a held capture and its landing.
    owed: Vec<(usize, Option<usize>)>,
    /// The labels that a landing or a restore gave this tenure since their last end.
    obtained: Vec<Label>,
    /// The drops behind which this tenure got a label, each by its number with the label:
    /// by a landing here, or by a restore that holds the label from behind the drop.
    kept: Vec<(usize, Label)>,
    /// The captures, by their instants, that a tenure recorded while it kept the label
    /// from behind the drop of this number.
    handed_on: Vec<(u32, usize)>,
    /// The ends and the expired lookups of a dropped cut's label in a later tenure that no
    /// row gave it. Each shows that the tenure held the label all the same.
    assumed: usize,
    /// The covers of the spared entry's invalidations that landed.
    settled: Vec<Cover>,
    /// Whether a capture stands ahead of every landing of its label.
    hollow: bool,
    /// The held captures whose entry their activation's retained set holds.
    members: Vec<usize>,
    faults: Vec<Fault>,
    /// The members and the losses that stand only where no interval which covers version 0
    /// by its key alone took the entry out. No row says whether one did.
    open_members: Vec<usize>,
    open: Vec<Fault>,
}

impl State {
    fn landing(&self, label: Label) -> Option<&Landing> {
        self.landings.iter().find(|landing| landing.label == label)
    }

    fn is_covered(&self, landing: &Landing) -> bool {
        self.is_covered_by(landing, covers)
    }

    fn is_covered_by(&self, landing: &Landing, by: fn(Cover, Option<u64>) -> bool) -> bool {
        self.covered.contains(&landing.label)
            || (self.covers.iter()).any(|&cover| by(cover, landing.version))
    }

    /// Breaks the rule `broken`, where there is one, at `unit`.
    fn fail_by(&mut self, broken: Broken, unit: &Unit<'_>) {
        self.faults.extend(broken.map(|(text, check)| Fault {
            text,
            op: unit.row.op,
            kind: unit.row.kind,
            own: ![LIVE_ONLY, UNCAPTURED, REVIVED].contains(&text),
            at: (unit.row.responded.map_or(0, |at| at.0), check, 0),
            lost: None,
        }));
    }
}

/// Whether `cover` takes out a publication of `version`. Each interval of a key takes out
/// one of version 0, whatever numbers it holds.
fn covers(cover: Cover, version: Option<u64>) -> bool {
    version == Some(0) || names(cover, version)
}

/// Whether `cover` names `version` by its number. A publication of no version is named by no
/// interval.
fn names(cover: Cover, version: Option<u64>) -> bool {
    match (cover, version) {
        (Cover::All, _) => true,
        (Cover::Range { .. }, None) => false,
        (Cover::Range { lo, hi }, Some(version)) => (lo..=hi).contains(&version),
    }
}

/// A deadline counts whole seconds up to a horizon, which stands for none.
fn lapsed(deadline: Option<u64>, second: u64) -> bool {
    let horizon = u64::from(u32::MAX);
    second >= deadline.unwrap_or(horizon).min(horizon)
}

fn unanswered(row: &Row) -> bool {
    matches!(
        row.outcome,
        Some(Outcome::NoInformation(
            NoInformation::TimedOut | NoInformation::Cancelled
        ))
    )
}

struct Judge<'r> {
    rows: &'r [Row],
    key: KeyId,
    started: Vec<Started>,
    given_up: Vec<GivenUp>,
    /// An entry with the unanswered invalidations that a fact row says did not cover it.
    spared: Option<(Label, Vec<OpId>)>,
    units: Vec<Unit<'r>>,
    held: Vec<Held>,
}

impl<'r> Judge<'r> {
    fn of(rows: &'r [Row], key: KeyId) -> Self {
        let mut started = vec![Started {
            at: 0,
            tenure: Tenure::INITIAL,
            cut: None,
            op: OpId(0),
        }];
        let instant = |row: &Row| row.responded.map_or(0, |at| at.0);
        let recorded = |kind: ActionKind| {
            let mut found: Vec<&Row> = (rows.iter())
                .filter(|row| row.kind == kind && row.records_event())
                .collect();
            found.sort_by_key(|row| instant(row));
            found
        };
        for row in recorded(ActionKind::Restart) {
            let last = started.last().map_or(Tenure::INITIAL, |of| of.tenure);
            let next = Tenure {
                g: last.g + 1,
                a: 0,
            };
            started.push(Started {
                at: instant(row),
                tenure: row.tenure.unwrap_or(next),
                cut: row.cut,
                op: row.op,
            });
        }
        let captures = recorded(ActionKind::Captured);
        let mut judge = Self {
            rows,
            key,
            started,
            given_up: Vec::new(),
            spared: None,
            units: Vec::new(),
            held: Vec::new(),
        };
        judge.given_up = (1..judge.started.len())
            .filter_map(|by| judge.drop_of(by))
            .collect();
        let started = &judge.started;
        let mut held = Vec::<Held>::new();
        for (by, start) in started.iter().enumerate().skip(1) {
            if start.cut.is_none() || judge.given_up.iter().any(|drop| drop.by == by) {
                continue;
            }
            let ahead = |row: &&&Row| row.cut == start.cut && instant(row) < start.at;
            for row in captures.iter().filter(ahead) {
                let Some(label) = row.label.filter(|_| row.key() == Some(key)) else {
                    continue;
                };
                held.push(Held {
                    by,
                    label,
                    units: row.captured_units,
                    op: row.op,
                    at: instant(row),
                });
            }
        }
        judge.held = held;
        judge.units = rows.iter().filter_map(|row| judge.unit(row, key)).collect();
        for by in 1..judge.started.len() {
            for below in 0..by {
                let row = (rows.iter()).find(|row| {
                    row.kind == ActionKind::Restart
                        && row.responded.map(|at| at.0) == Some(judge.started[by].at)
                });
                let at = judge.started[by].at;
                judge.units.extend(row.map(|row| Unit {
                    row,
                    what: What::Activation(by),
                    tenures: (below, below),
                    from: at,
                    to: at,
                }));
            }
        }
        judge
    }

    /// The number of the tenure that recorded `row`.
    fn tag(&self, row: &Row) -> usize {
        let active = |at| self.started.iter().rposition(|start| start.at <= at);
        (row.tenure)
            .and_then(|tenure| self.number(tenure))
            .or_else(|| active(row.interval().0))
            .unwrap_or(0)
    }

    fn number(&self, tenure: Tenure) -> Option<usize> {
        (self.started.iter()).position(|start| start.tenure == tenure)
    }

    /// Whether tenure `by` used its cut: by "a restore from the activation's cut, a live
    /// lookup, eviction, expiry, visibility end, publication, replacement or
    /// invalidation, or an acknowledged live fill", each of a row that carries
    /// information.
    fn uses_cut(&self, by: usize) -> bool {
        self.rows.iter().any(|row| {
            let live = !row.evidence.is_recovery();
            let uses = match row.kind {
                ActionKind::Restore => row.cut == self.started[by].cut,
                ActionKind::Fill => live && row.outcome == Some(Outcome::Acknowledged),
                ActionKind::Lookup
                | ActionKind::Evict
                | ActionKind::Expire
                | ActionKind::VisibilityEnded
                | ActionKind::Publish
                | ActionKind::Replace
                | ActionKind::Invalidate => live,
                _ => false,
            };
            uses && row.records_event() && self.tag(row) == by
        })
    }

    /// The rows of `kind` that tenure `by` recorded of its own cut ahead of the next
    /// activation, by their instants, and none where it used the cut.
    fn of_load(&self, by: usize, kind: ActionKind) -> Vec<(u32, &'r Row)> {
        let start = &self.started[by];
        let next = self.started.get(by + 1).map_or(u32::MAX, |next| next.at);
        if start.cut.is_none() || self.uses_cut(by) {
            return Vec::new();
        }
        let rows = self.rows.iter().filter(|row| {
            row.kind == kind
                && row.records_event()
                && (row.tenure, row.cut) == (Some(start.tenure), start.cut)
        });
        let rows = rows.filter_map(|row| Some((row.responded?.0, row)));
        rows.filter(|&(at, _)| start.at < at && at < next).collect()
    }

    /// The drop of the cut that activation `by` names, where it counts: a `Dropped` row
    /// with "that activation's tenure and cut", a load cause that counts, "and a response
    /// ordinal after that activation and before the next activation".
    fn drop_of(&self, by: usize) -> Option<GivenUp> {
        let drops = self.of_load(by, ActionKind::Dropped).into_iter();
        let drops = drops.filter(|(_, row)| row.load_cause.is_some_and(LoadCause::counts));
        let at = drops.map(|(at, _)| at).min()?;
        let cut = self.started[by].cut;
        let captured = self.rows.iter().filter(|row| {
            row.kind == ActionKind::Captured
                && row.records_event()
                && row.cut == cut
                && row.responded.is_some_and(|answered| answered.0 < at)
        });
        let labels = captured.filter_map(|row| row.label).collect();
        Some(GivenUp { by, at, labels })
    }

    /// The drops that speak of `label` in the state's tenure: "A label that the dropped
    /// cut captured ahead of the drop is held in a later tenure by a row alone", and "At
    /// and below that tenure the drop changes nothing".
    fn drops_of(&self, state: &State, label: Label) -> Vec<usize> {
        let drops = self.given_up.iter().enumerate();
        let drops = drops.filter(|(_, of)| of.by < state.tenure && of.labels.contains(&label));
        drops.map(|(number, _)| number).collect()
    }

    /// "An end or an expired lookup of it in a tenure that held it by no row shows that
    /// the tenure held it all the same and is no failure by itself, and the orders that
    /// need the fewest such rows decide the key."
    fn assume(&self, state: &mut State, label: Label) {
        if !self.drops_of(state, label).is_empty() && !state.obtained.contains(&label) {
            state.assumed += 1;
        }
    }

    /// The first activation that the history forbids, whatever the orders of its keys
    /// say. One of a cut that an earlier tenure gave up fails: "the activation names a
    /// cut that" counts "as dropped for an earlier activation". Behind a capture, so does
    /// one "that names no cut or names a cut with neither a matching capture nor a prior
    /// cut record", unless damage of the whole volume stands between the latest capture
    /// and the tenure's first answered lookup. "For an activation that names no cut" a
    /// counted drop for "the latest earlier activation naming a cut" admits it as well,
    /// where no capture and no cut record stands "strictly between the drop ordinal and
    /// the judged cold start's activation ordinal".
    fn forbidden_start(&self) -> Option<Fault> {
        let recorded = |kind: ActionKind| {
            let rows = self.rows.iter().filter(move |row| row.kind == kind);
            let rows = rows.filter(|row| row.records_event());
            rows.filter_map(|row| Some((row.responded?.0, row)))
        };
        (1..self.started.len()).find_map(|by| {
            let start = &self.started[by];
            let fault = |text, at| Fault {
                text,
                op: start.op,
                kind: ActionKind::Restart,
                own: false,
                at: (at, 0, 0),
                lost: None,
            };
            let of_cut = |of: &&GivenUp| of.by < by && self.started[of.by].cut == start.cut;
            if start.cut.is_some() && self.given_up.iter().any(|of| of_cut(&of)) {
                return Some(fault(UNRECORDED_CUT, start.at));
            }
            let ahead = |kind| recorded(kind).filter(|of| of.0 < start.at);
            let captured = ahead(ActionKind::Captured).map(|of| of.0).max()?;
            let mut of_it = ahead(ActionKind::Captured).chain(ahead(ActionKind::CutRecorded));
            if start.cut.is_some() && of_it.any(|of| of.1.cut == start.cut) {
                return None;
            }
            let first = self.first_reply(by);
            let volume = recorded(ActionKind::Damaged).any(|(at, row)| {
                row.damaged_unit.is_none()
                    && self.tag(row) <= by
                    && captured < at
                    && first.is_none_or(|first| at < first)
            });
            let latest = (1..by).rfind(|&of| self.started[of].cut.is_some());
            let given_up = self.given_up.iter().find(|of| Some(of.by) == latest);
            let behind_drop = start.cut.is_none()
                && given_up.is_some_and(|drop| {
                    let mut since =
                        ahead(ActionKind::Captured).chain(ahead(ActionKind::CutRecorded));
                    !since.any(|of| drop.at < of.0)
                });
            let end = self.started.get(by + 1).map_or(u32::MAX, |next| next.at);
            let text = if start.cut.is_some() {
                UNRECORDED_CUT
            } else {
                COLD_START
            };
            (!volume && !behind_drop).then(|| fault(text, end))
        })
    }

    /// The instant at which tenure `by` first answered a lookup of the key with a miss. What
    /// was sent behind it explains nothing that it had missed.
    fn first_miss(&self, by: usize) -> Option<u32> {
        let missed = self.rows.iter().filter(|row| {
            row.kind == ActionKind::Lookup
                && !row.evidence.is_recovery()
                && row.key() == Some(self.key)
                && row.outcome == Some(Outcome::Missing)
                && self.tag(row) == by
        });
        missed.filter_map(|row| Some(row.responded?.0)).min()
    }

    /// The instant at which tenure `by` first answered a lookup, whatever the reply said.
    fn first_reply(&self, by: usize) -> Option<u32> {
        let answered = self.rows.iter().filter(|row| {
            row.kind == ActionKind::Lookup
                && self.tag(row) == by
                && (row.outcome).is_some_and(Outcome::is_answer)
        });
        answered.map(|row| row.responded.map_or(0, |at| at.0)).min()
    }

    fn unit(&self, row: &'r Row, key: KeyId) -> Option<Unit<'r>> {
        let own = row.key() == Some(key);
        let acknowledged = row.outcome == Some(Outcome::Acknowledged);
        let unavailable = row.clock == Some(ClockSample::Unavailable);
        let what = match row.kind {
            ActionKind::Captured if own && row.records_event() => What::Capture,
            _ if row.evidence.is_recovery() => return None,
            ActionKind::Fill if own && acknowledged => What::Fill,
            ActionKind::Publish | ActionKind::Replace if own => What::Publication,
            ActionKind::Invalidate
                if own && (acknowledged || (unanswered(row) && !unavailable)) =>
            {
                What::Invalidation
            }
            ActionKind::Lookup
                if row.acquired_key() == Some(key)
                    && matches!(row.outcome, Some(Outcome::Hit | Outcome::Expired)) =>
            {
                What::Lookup
            }
            ActionKind::Expire | ActionKind::Evict | ActionKind::VisibilityEnded
                if own && row.records_event() =>
            {
                What::End
            }
            ActionKind::Restore if row.records_event() && own => What::Restore,
            ActionKind::Restore if row.records_event() => What::Resumption,
            _ if row.sample().is_some() => What::Sample,
            _ => return None,
        };
        let (from, to) = row.interval();
        let tag = self.tag(row);
        let tenures = match row.target.filter(|_| unanswered(row)) {
            None => (tag, tag),
            Some(Place::In(tenure)) => (self.number(tenure)?, self.number(tenure)?),
            Some(Place::AtLeast(floor)) => {
                let latest = self.started.iter().rposition(|start| start.at <= to);
                (self.number(floor)?, latest?)
            }
        };
        Some(Unit {
            row,
            what,
            tenures,
            from,
            to,
        })
    }

    /// Whether damage excuses the omission of a held capture, where the activation is
    /// held to the captures of `owed`: a damage row behind it, at or below the activated
    /// tenure and ahead of that tenure's first answered lookup, on a unit that the
    /// capture names or on the whole volume.
    ///
    /// The row units that a restore can have read are those of every capture of the
    /// entry in its cut ahead of the restoring tenure's activation. For each of them,
    /// were it the one read, some capture on it that the activation is held to has to
    /// be left with nothing that excuses it: no damage of its row unit behind the
    /// capture and behind the restore's start, and no damage of its payload unit
    /// behind the capture. Only then does the restore retire the damage ahead of it on
    /// those row units. One unit whose captures all stay excused leaves a doubt, and a
    /// doubt retires nothing. No restore retires damage of a payload unit.
    ///
    /// A restore undoes an end ahead of it in the order, so the activation is held to
    /// each capture ahead of the restore again. An end of a later tenure stands behind
    /// the restore, also where the restore answered behind that end: the captures that
    /// it took out answer for no unit. The restore has to name the activation's cut. One
    /// of an earlier tenure counts only where it answered ahead of the activation, and
    /// one of the activated tenure counts whenever it answered.
    fn is_excused(&self, held: usize, owed: &[(usize, Option<usize>)]) -> bool {
        let Held {
            by,
            label,
            units,
            at,
            ..
        } = self.held[held];
        let rows = self.rows;
        let cut = self.started[by].cut;
        let instant = |row: &Row| row.responded.map_or(0, |at| at.0);
        let first = self.first_reply(by);
        let refusals = self.of_load(by, ActionKind::LoadRefused);
        let refused = refusals.iter().map(|of| of.0).min();
        let damage: Vec<&Row> = (rows.iter())
            .filter(|row| {
                row.kind == ActionKind::Damaged
                    && row.records_event()
                    && self.tag(row) <= by
                    && first.is_none_or(|first| instant(row) < first)
            })
            .collect();
        let of_refusal = |row: &Row, behind: u32| {
            let named = |of: &(u32, &Row)| of.1.damaged_unit == row.damaged_unit;
            behind < instant(row)
                && row.damaged_unit.is_some()
                && refused.is_some_and(|refused| instant(row) < refused)
                && refusals.iter().any(named)
        };
        let struck = |unit: u32, behind: u32| {
            (damage.iter()).any(|row| {
                behind < instant(row) && row.damaged_unit.is_none_or(|damaged| damaged == unit)
            })
        };
        let retires = |restore: &Row, unit: u32, damaged: u32| {
            let (start, _) = restore.interval();
            let activated = self.started[self.tag(restore)].at;
            let read: Vec<u32> = (self.held.iter())
                .filter(|held| (held.by, held.label) == (by, label) && held.at < activated)
                .filter_map(|held| held.units.map(|(row_unit, _)| row_unit))
                .collect();
            let leaves_one = |&read: &u32| {
                (owed.iter().map(|&(number, _)| &self.held[number])).any(|other| {
                    other.label == label
                        && other.units.is_some_and(|(row_unit, payload_unit)| {
                            row_unit == read
                                && !struck(row_unit, other.at.max(start))
                                && !struck(payload_unit, other.at)
                                && !damage.iter().any(|row| of_refusal(row, other.at))
                        })
                })
            };
            damaged < start && read.contains(&unit) && read.iter().all(leaves_one)
        };
        let retired = |unit: u32, damaged: u32| {
            let of_entry = |row: &&Row| {
                row.kind == ActionKind::Restore
                    && row.records_event()
                    && (row.label, row.cut) == (Some(label), cut)
            };
            let counts = |row: &&Row| self.tag(row) == by || instant(row) < self.started[by].at;
            (rows.iter().filter(of_entry).filter(counts)).any(|row| retires(row, unit, damaged))
        };
        damage.iter().any(|row| {
            let of_its_units = |unit: u32| {
                units.is_some_and(|(row_unit, payload_unit)| {
                    unit == payload_unit || (unit == row_unit && !retired(unit, instant(row)))
                })
            };
            of_refusal(row, at) || (at < instant(row) && row.damaged_unit.is_none_or(of_its_units))
        })
    }

    /// Whether `first` takes effect ahead of `second` in every order that holds
    /// both in one tenure.
    fn precedes(&self, first: usize, second: usize) -> bool {
        let (first, second) = (&self.units[first], &self.units[second]);
        let sampled = first.row.sample().zip(second.row.sample());
        first.to < second.from || sampled.is_some_and(|(first, second)| first < second)
    }

    /// Whether the unplaced operation `at` may take effect next, in `tenure`.
    fn admits(&self, placed: &[Option<usize>], at: usize, tenure: usize) -> bool {
        placed.iter().enumerate().all(|(other, place)| match place {
            Some(place) => *place != tenure || !self.precedes(at, other),
            None if other == at => true,
            None => {
                let last = self.units[other].tenures.1;
                last > tenure || (last == tenure && !self.precedes(other, at))
            }
        })
    }

    fn place(&self, placed: &mut Vec<Option<usize>>, state: &State, tally: &mut Readings) {
        if placed.iter().all(Option::is_some) {
            let mut last = state.clone();
            self.enter(&mut last, self.started.len());
            tally.count(last);
            return;
        }
        for at in 0..self.units.len() {
            let (first, last) = self.units[at].tenures;
            for tenure in first.max(state.tenure)..=last {
                if placed[at].is_some() || !self.admits(placed, at, tenure) {
                    continue;
                }
                let mut entered = state.clone();
                self.enter(&mut entered, tenure);
                placed[at] = Some(tenure);
                for next in self.take(&self.units[at], &entered) {
                    self.place(placed, &next, tally);
                }
                placed[at] = None;
            }
        }
    }

    /// Ends the state's tenure and starts the next one, up to `tenure`.
    fn enter(&self, state: &mut State, tenure: usize) {
        while state.tenure < tenure {
            self.end_tenure(state);
            state.tenure += 1;
            if state.tenure < self.started.len() {
                self.start_tenure(state);
            }
        }
    }

    fn start_tenure(&self, state: &mut State) {
        state.second = 0;
        for (_, _, revoked) in &mut state.fills {
            revoked.push(Cover::All);
        }
        state.gone.clear();
        state.passed.clear();
        state.restored.clear();
        state.refused.clear();
        state.resumed = false;
        let covered = state.landings.iter();
        let covered = covered.filter(|of| state.is_covered_by(of, names));
        state.accounted = covered.map(|landing| landing.label).collect();
        state.late.clear();
        state.owed.clear();
        state.obtained.clear();
        state.kept.clear();
        for (number, held) in self.held.iter().enumerate() {
            if held.by != state.tenure {
                continue;
            }
            let stood = (state.captured.iter()).find(|captured| captured.0 == number);
            let place = stood.and_then(|captured| captured.1);
            let owed = place.is_none_or(|place| {
                let superseded = place + 1 < state.landings.len();
                !state.landings[place].witness && !superseded && !state.ended.contains(&number)
            });
            if owed {
                state.owed.push((number, place));
            }
        }
    }

    fn end_tenure(&self, state: &mut State) {
        let owed = std::mem::take(&mut state.owed);
        for &(number, place) in &owed {
            let held = &self.held[number];
            let landing = place.map(|place| &state.landings[place]);
            let taken = landing.is_some_and(|landing| state.accounted.contains(&landing.label));
            let restored = state.restored.contains(&held.label);
            let open = !taken
                && !restored
                && landing.is_some_and(|landing| landing.version == Some(0))
                && self.is_zero_covered(state.tenure);
            if open && self.is_paged(held) {
                continue;
            }
            let late = landing.is_some_and(|landing| state.late.contains(&landing.label));
            if restored || !(taken || late) {
                let members = if open {
                    &mut state.open_members
                } else {
                    &mut state.members
                };
                members.push(number);
            }
            if restored || taken || self.is_excused(number, &owed) {
                continue;
            }
            let refused = state.refused.contains(&held.label);
            let fault = Fault {
                text: if refused { STALE } else { LOST },
                op: held.op,
                kind: ActionKind::Captured,
                own: false,
                at: (
                    self.started[state.tenure].at,
                    if refused { 1 } else { 2 },
                    held.at,
                ),
                lost: Some((held.label, landing.map(|landing| landing.attempt))),
            };
            let faults = if open {
                &mut state.open
            } else {
                &mut state.faults
            };
            faults.push(fault);
        }
    }

    /// Whether an acknowledged invalidation of an interval without the number 0 can have
    /// covered version 0 of the key ahead of the load of tenure `by`: one that went to a tenure
    /// below, whenever its answer was recorded, but for one that went out behind the first miss
    /// of the key in `by`, or one that went out to this tenure ahead of its activation.
    fn is_zero_covered(&self, by: usize) -> bool {
        let missed = self.first_miss(by);
        self.units.iter().any(|unit| {
            let of = unit.tenures.1;
            let without = |cover: Cover| !names(cover, Some(0));
            let ahead = missed.is_none_or(|missed| unit.from < missed);
            unit.what == What::Invalidation
                && !unanswered(unit.row)
                && unit.row.covers.is_some_and(without)
                && ((of < by && ahead) || (of == by && unit.from < self.started[by].at))
        })
    }

    /// Whether a fact row ahead of the activation says that a page holds the cover of the
    /// entry of `held`: an exclusion that names no frozen identity. Each is taken as evidence
    /// of the load.
    fn is_paged(&self, held: &Held) -> bool {
        self.rows.iter().any(|row| {
            row.kind == ActionKind::Persistence
                && row.records_event()
                && row.fact == Some(DurableFact::RecoveryExclusion)
                && row.frozen.is_none()
                && (row.key(), row.label) == (Some(self.key), Some(held.label))
                && row
                    .responded
                    .is_some_and(|at| at.0 < self.started[held.by].at)
        })
    }

    /// The states that `unit` may leave where it takes effect next.
    fn take(&self, unit: &Unit<'_>, before: &State) -> Vec<State> {
        let row = unit.row;
        let mut state = before.clone();
        state.second = state.second.max(row.sample().unwrap_or(0));
        match (unit.what, row.label) {
            (What::Fill, Some(label)) => state.fills.push((row.op, label, Vec::new())),
            (What::Publication, Some(label)) => return self.publish(unit, label, state),
            (What::Invalidation, _) => {
                let mut covered = state.clone();
                let explains = if unanswered(row) {
                    self.first_miss(state.tenure)
                        .is_none_or(|missed| unit.from < missed)
                } else {
                    unit.from < self.started[state.tenure].at
                };
                let cover = row.covers.unwrap_or(Cover::All);
                let named = (state.landings.iter()).filter(|of| names(cover, of.version));
                let named = named.map(|landing| landing.label);
                if explains {
                    covered.accounted.extend(named);
                } else if unanswered(row) {
                    covered.late.extend(named);
                }
                let present = covered.landings.iter().map(|landing| landing.label);
                match row.covers {
                    None => covered.covered.extend(present),
                    Some(cover) => covered.covers.push(cover),
                }
                for (_, _, revoked) in &mut covered.fills {
                    revoked.push(row.covers.unwrap_or(Cover::All));
                }
                if unanswered(row) {
                    if self.spares(row) {
                        if self.is_spared_covered(&covered) && !self.is_spared_covered(&state) {
                            return vec![state];
                        }
                        covered.settled.extend(row.covers);
                    }
                    return vec![state, covered];
                }
                return vec![covered];
            }
            (What::Lookup, Some(label)) => {
                let broken = self.look_up(unit, label, &state);
                state.fail_by(broken, unit);
                if self.is_revived(row, label, &state)
                    && let Some(fault) = state.faults.last_mut()
                {
                    fault.text = REVIVED;
                }
                if row.outcome == Some(Outcome::Expired) {
                    self.assume(&mut state, label);
                }
            }
            (What::End, Some(label)) => self.end(unit, label, &mut state),
            (What::Restore, Some(label)) => self.restore(unit, label, &mut state),
            (What::Resumption, _) => {
                state.resumed |= row.cut.is_some() && row.cut == self.started[state.tenure].cut;
            }
            (What::Capture, _) => {
                state.seen.extend(row.label);
                let stood =
                    (state.landings.iter()).position(|landing| row.label == Some(landing.label));
                let is_held =
                    |&held: &usize| row.responded.map(|at| at.0) == Some(self.held[held].at);
                state.hollow |= stood.is_none();
                let captured = (0..self.held.len()).filter(is_held);
                state.captured.extend(captured.map(|held| (held, stood)));
                let at = row.responded.map_or(0, |at| at.0);
                let kept = state.kept.iter().filter(|kept| Some(kept.1) == row.label);
                let handed: Vec<_> = kept.map(|&(drop, _)| (at, drop)).collect();
                state.handed_on.extend(handed);
            }
            (What::Activation(by), _) => state.passed.push(by),
            _ => {}
        }
        vec![state]
    }

    fn publish(&self, unit: &Unit<'_>, label: Label, mut state: State) -> Vec<State> {
        let row = unit.row;
        let fill = (state.fills.iter()).position(|fill| (fill.0, fill.1) == (row.op, label));
        let fill = fill.map(|fill| state.fills.remove(fill));
        let revoked = (fill.iter())
            .any(|(_, _, revoked)| revoked.iter().any(|&cover| covers(cover, row.version)));
        let refusal = if row.clock == Some(ClockSample::Unavailable) {
            Some(UNSAMPLED)
        } else if revoked {
            Some(REVOKED)
        } else if fill.is_none() {
            Some(UNFILLED)
        } else if state.landing(label).is_some() {
            Some(TWICE)
        } else {
            lapsed(row.deadline, state.second).then_some(LATE_PUBLICATION)
        };
        let answered = row.outcome == Some(Outcome::Acknowledged);
        if answered && refusal.is_some() {
            state.fail_by(refusal.map(|text| (text, 1)), unit);
            return vec![state];
        }
        let barred = state.seen.contains(&label) && self.drops_of(&state, label).is_empty();
        let lands = unanswered(row) && !barred;
        if !answered && (!lands || refusal.is_some()) {
            return vec![state];
        }
        let of_it = self.spared.as_ref().is_some_and(|of| of.0 == label);
        if of_it
            && state
                .settled
                .iter()
                .any(|&cover| covers(cover, row.version))
        {
            return if answered { Vec::new() } else { vec![state] };
        }
        let mut landed = state.clone();
        landed.landings.push(Landing {
            label,
            attempt: (self.units.iter())
                .position(|other| std::ptr::eq(other.row, row))
                .unwrap_or(0),
            version: row.version,
            deadline: row.deadline,
            tenure: state.tenure,
            witness: row.provider.is_some(),
        });
        landed.obtained.push(label);
        let drops = self.drops_of(&landed, label).into_iter();
        landed.kept.extend(drops.map(|drop| (drop, label)));
        if answered {
            vec![landed]
        } else {
            vec![state, landed]
        }
    }

    /// Whether the invalidation of `row` is one that the entry was spared from.
    fn spares(&self, row: &Row) -> bool {
        (self.spared.as_ref()).is_some_and(|(_, settled)| settled.contains(&row.op))
    }

    fn is_spared_covered(&self, state: &State) -> bool {
        let landing = self.spared.as_ref().and_then(|of| state.landing(of.0));
        landing.is_some_and(|landing| state.is_covered(landing))
    }

    /// Whether the state's tenure started from a cut and `landing` took hold
    /// below it, with the witness: no load can hold such an entry.
    fn is_live_only(&self, state: &State, landing: &Landing) -> bool {
        self.started[state.tenure].cut.is_some() && landing.witness && landing.tenure < state.tenure
    }

    /// Whether `row` is a hit of a label that the state's tenure did not get from behind each
    /// drop that speaks of it. "A hit of the label there that no order of the key supplies so
    /// fails as the revival of a recovery-safe exclusion", also where the hit breaks a rule of
    /// the key model as well.
    fn is_revived(&self, row: &Row, label: Label, state: &State) -> bool {
        let kept = |&drop: &usize| state.kept.contains(&(drop, label));
        row.outcome == Some(Outcome::Hit) && !self.drops_of(state, label).iter().all(kept)
    }

    /// The rule that a hit or an expired lookup of `label` breaks here.
    fn look_up(&self, unit: &Unit<'_>, label: Label, state: &State) -> Broken {
        let row = unit.row;
        let hit = row.outcome == Some(Outcome::Hit);
        let Some(landing) = state.landing(label) else {
            let later = self.units.iter().any(|other| {
                other.what == What::Publication
                    && other.row.label == Some(label)
                    && other.row.outcome == Some(Outcome::Acknowledged)
                    && other.tenures.0 > state.tenure
            });
            let text = if later { LATER_HIT } else { UNPUBLISHED_HIT };
            return Some((if hit { text } else { NOT_LAPSED }, 1));
        };
        let dated = landing.tenure == state.tenure;
        let past = lapsed(landing.deadline, row.sample().unwrap_or(0));
        let (covered, gone) = (state.is_covered(landing), state.gone.contains(&label));
        let own = if !hit {
            (covered || gone || (dated && !past)).then_some((NOT_LAPSED, 2))
        } else if covered {
            Some((COVERED_HIT, 2))
        } else if gone {
            Some((REMOVED_HIT, 3))
        } else {
            (dated && past).then_some((LATE_HIT, 4))
        };
        own.or_else(|| self.is_revived(row, label, state).then_some((REVIVED, 5)))
            .or_else(|| self.is_live_only(state, landing).then_some((LIVE_ONLY, 5)))
    }

    /// Marks the label's end, or its return, for each cut that holds it and whose
    /// activation the state's tenure has not passed.
    fn mark(&self, state: &mut State, label: Label, ended: bool) {
        for (number, _) in state.captured.clone() {
            let held = &self.held[number];
            if held.label != label || held.by <= state.tenure || state.passed.contains(&held.by) {
                continue;
            }
            state.ended.retain(|&other| other != number);
            if ended {
                state.ended.push(number);
            }
        }
    }

    fn end(&self, unit: &Unit<'_>, label: Label, state: &mut State) {
        let row = unit.row;
        let Some(landing) = state.landing(label).cloned() else {
            return state.fail_by(Some((UNPUBLISHED_END, 1)), unit);
        };
        let covered = state.is_covered(&landing);
        if covered || state.gone.contains(&label) {
            // A visibility end can report a removal that another row made.
            let text = if covered { COVERED_END } else { SECOND_END };
            let selects = row.kind != ActionKind::VisibilityEnded;
            return state.fail_by(selects.then_some((text, 2)), unit);
        }
        let eviction = row.is_logical_eviction();
        let current = |fill: &(OpId, Label, Vec<Cover>)| !fill.2.contains(&Cover::All);
        let early = landing.tenure == state.tenure && !lapsed(landing.deadline, state.second);
        let own = if eviction && state.fills.iter().any(current) {
            Some((FILL_CURRENT, 3))
        } else if early && row.kind == ActionKind::Expire {
            Some((EARLY_EXPIRY, 4))
        } else {
            (early && row.cause == Some(VisibilityCause::Expiry)).then_some((EARLY_END, 4))
        };
        if own.is_some() {
            return state.fail_by(own, unit);
        }
        self.assume(state, label);
        state.obtained.retain(|&other| other != label);
        state.kept.retain(|kept| kept.1 != label);
        state.gone.push(label);
        self.mark(state, label, true);
        if eviction && !state.resumed {
            state.refused.push(label);
        } else if self.is_live_only(state, &landing) {
            state.fail_by(Some((LIVE_ONLY, 5)), unit);
        }
    }

    fn restore(&self, unit: &Unit<'_>, label: Label, state: &mut State) {
        let cut = self.started[state.tenure].cut;
        let captured =
            (self.held.iter()).any(|held| held.by == state.tenure && held.label == label);
        let broken = match state.landing(label) {
            _ if cut.is_none() || unit.row.cut != cut => Some((UNNAMED, 1)),
            None => Some((UNPUBLISHED_RESTORE, 2)),
            Some(landing) if state.is_covered(landing) => Some((COVERED_RESTORE, 3)),
            Some(landing) if !captured || landing.tenure == state.tenure => Some((UNCAPTURED, 4)),
            Some(landing) => self.is_live_only(state, landing).then_some((LIVE_ONLY, 5)),
        };
        state.fail_by(broken, unit);
        state.gone.retain(|&gone| gone != label);
        self.mark(state, label, false);
        state.restored.push(label);
        state.resumed = true;
        state.obtained.push(label);
        let drops = self.drops_of(state, label);
        let mut read = self
            .held
            .iter()
            .filter(|held| held.by == state.tenure && held.label == label);
        let stands = |held: &Held, drop: usize| {
            held.at < self.given_up[drop].at || state.handed_on.contains(&(held.at, drop))
        };
        if read.any(|held| drops.iter().all(|&drop| stands(held, drop))) {
            state.kept.extend(drops.iter().map(|&drop| (drop, label)));
        }
    }
}

/// What the orders gave in the two readings of a cover of version 0 that no row shows: as
/// one that took nothing out, and as one that took out what it can have.
#[derive(Default)]
struct Readings {
    none: Tally,
    all: Tally,
}

impl Readings {
    fn count(&mut self, mut order: State) {
        self.all.count(order.clone());
        order.faults.append(&mut order.open);
        order.members.append(&mut order.open_members);
        self.none.count(order);
    }

    /// The fault of both readings, or the capture of an entry of which nobody can tell
    /// whether it was lost, where the history stands in the second reading alone.
    fn answer(self, first: (OpId, ActionKind)) -> Option<Fault> {
        let open = self.all.open;
        let none = self.none.answer(first)?;
        let text = NOT_KNOWN;
        let (kind, lost) = (ActionKind::Captured, None);
        let unknown = Fault {
            text,
            kind,
            lost,
            ..open.unwrap_or(none)
        };
        Some(self.all.answer(first).unwrap_or(unknown))
    }
}

/// What the orders gave so far.
#[derive(Default)]
struct Tally {
    /// The first fault of the order that gets furthest: among the orders that
    /// keep each rule of the key model, and among all.
    legal: Option<Fault>,
    any: Option<Fault>,
    passes: bool,
    /// The fewest assumed holds of an order that keeps each rule of the key model. The
    /// orders that assume more count for nothing.
    fewest: Option<usize>,
    /// Of the orders that break no rule but by a loss: whether each has a hollow capture,
    /// and the members in every one of them and in some.
    members: Option<(bool, Vec<usize>, Vec<usize>)>,
    /// The landings of the orders that break no rule.
    borne: Vec<(Label, Option<usize>)>,
    /// The lost entries of the orders that lose entries and break no other rule.
    doubts: Vec<Fault>,
    /// The first open loss of an order that breaks no rule.
    open: Option<Fault>,
}

impl Tally {
    /// Counts the members of `order`, which breaks no rule but by a loss. A capture shows
    /// that its label landed, so an order in which one stands ahead of every landing counts
    /// only where each order has such a capture.
    fn keep(&mut self, order: &State) {
        if self.members.as_ref().is_none_or(|of| of.0 && !order.hollow) {
            let members = order.members.clone();
            self.members = Some((order.hollow, members.clone(), members));
        }
        let counts = |of: &&mut (bool, _, _)| of.0 == order.hollow;
        if let Some((_, always, ever)) = self.members.as_mut().filter(counts) {
            always.retain(|member| order.members.contains(member));
            ever.extend(&order.members);
        }
    }

    fn count(&mut self, order: State) {
        let at = |fault: &Fault| fault.at;
        let first = order.faults.iter().copied().min_by_key(at);
        self.any = self.any.into_iter().chain(first).max_by_key(at);
        if order.faults.iter().any(|fault| fault.own) {
            return;
        }
        if self.fewest.is_some_and(|fewest| fewest < order.assumed) {
            return;
        }
        if self.fewest != Some(order.assumed) {
            *self = Self {
                any: self.any,
                fewest: Some(order.assumed),
                ..Self::default()
            };
        }
        self.legal = self.legal.into_iter().chain(first).max_by_key(at);
        if order.faults.iter().all(|fault| fault.lost.is_some()) {
            self.keep(&order);
        }
        if order.faults.is_empty() {
            self.passes = true;
            let open = self.open.into_iter().chain(order.open.iter().copied());
            self.open = open.min_by_key(at);
            let landings = order.landings.iter();
            (self.borne).extend(landings.map(|landing| (landing.label, Some(landing.attempt))));
        } else if order.faults.iter().all(|fault| fault.lost.is_some()) {
            let landed = |fault: &&Fault| fault.lost.is_some_and(|(_, landing)| landing.is_some());
            self.doubts.extend(order.faults.iter().filter(landed));
        }
    }

    /// The first fault of the order that gets furthest, among the orders that keep
    /// each rule of the key model where there is one. `None` where the orders bear
    /// the history out.
    fn answer(self, (op, kind): (OpId, ActionKind)) -> Option<Fault> {
        let none = Fault {
            text: NO_ORDER,
            op,
            kind,
            own: true,
            at: (0, 0, 0),
            lost: None,
        };
        if !self.passes {
            return Some(self.legal.or(self.any).unwrap_or(none));
        }
        let stands = |doubt: &Fault| doubt.lost.is_some_and(|lost| !self.borne.contains(&lost));
        (self.doubts.iter().copied())
            .filter(stands)
            .min_by_key(|doubt| doubt.at)
    }
}

/// Whether the capture that answered at `at` is a member of the retained set of activation
/// `by`: in each order that breaks no rule but by a loss, and in some.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Membership {
    pub(super) by: usize,
    pub(super) at: u32,
    pub(super) always: bool,
    pub(super) ever: bool,
}

/// The membership of each capture of `key`, over the orders in which none of the
/// invalidations of `spared` covers the entry of its label. Each of those may still have
/// landed for another version. `None` where no order is left, and with `spared` also where
/// each one left has a capture ahead of every landing of its label: a binding speaks of an
/// entry that landed.
pub(super) fn memberships(
    rows: &[Row],
    key: KeyId,
    spared: Option<(Label, Vec<OpId>)>,
) -> Option<Vec<Membership>> {
    let mut judge = Judge::of(rows, key);
    let binds = spared.is_some();
    judge.spared = spared;
    let mut tally = Readings::default();
    let mut placed = vec![None; judge.units.len()];
    judge.place(&mut placed, &State::default(), &mut tally);
    let stands = |tally: Tally| tally.members.filter(|(hollow, ..)| !(binds && *hollow));
    let (_, always, ever) = stands(tally.all)?;
    let (_, none_always, none_ever) = stands(tally.none)?;
    let held = judge.held.iter().enumerate();
    let members = held.map(|(number, held)| Membership {
        by: held.by,
        at: held.at,
        always: always.contains(&number) && none_always.contains(&number),
        ever: ever.contains(&number) || none_ever.contains(&number),
    });
    Some(members.collect())
}

/// Each activation whose own tenure gave its cut up, by its number, with the number of
/// entries that the cut captured ahead of it: each key and label once.
pub(super) fn given_up(rows: &[Row]) -> Vec<(usize, usize)> {
    let judge = Judge::of(rows, KeyId(0));
    let entries = |of: &GivenUp| {
        let started = &judge.started[of.by];
        let captured = rows.iter().filter(|row| {
            row.kind == ActionKind::Captured
                && row.records_event()
                && row.cut == started.cut
                && row.responded.is_some_and(|at| at.0 < started.at)
        });
        let mut entries: Vec<_> = captured.map(|row| (row.key(), row.label)).collect();
        entries.sort_unstable_by_key(|of| (of.0.map(|key| key.0), of.1.map(|label| label.0)));
        entries.dedup();
        entries.len()
    };
    let given_up = judge.given_up.iter();
    given_up.map(|of| (of.by, entries(of))).collect()
}

/// The first of the failures that stand in the history: that of an activation that it
/// forbids, or that of the first of `keys` whose orders do not bear it out. Of the two the
/// one that shows first counts, and the activation where both show at one ordinal. A start is
/// judged where no key is as well. Where none stands, the first key that is not known does.
pub(super) fn judged(rows: &[Row], keys: &[KeyId]) -> Option<Fault> {
    let start = Judge::of(rows, KeyId(0)).forbidden_start();
    let keys = keys.iter().filter_map(|&key| definition(rows, key));
    let (open, broken): (Vec<Fault>, Vec<Fault>) = keys.partition(|of| of.text == NOT_KNOWN);
    let faults = start.into_iter().chain(broken.first().copied());
    let first = faults.min_by_key(|fault| fault.at.0);
    first.or(open.first().copied())
}

/// The rule that the legal orders of `key`'s operations among `rows` break, with
/// the row that breaks it, or `None` where they bear the history out. [`NOT_KNOWN`] stands in
/// the place of a rule where that rests on what no row says.
pub(super) fn definition(rows: &[Row], key: KeyId) -> Option<Fault> {
    let judge = Judge::of(rows, key);
    let mut tally = Readings::default();
    let mut placed = vec![None; judge.units.len()];
    judge.place(&mut placed, &State::default(), &mut tally);
    let first = rows.first().map(|row| (row.op, row.kind));
    tally.answer(first.unwrap_or((OpId(0), ActionKind::Restart)))
}
