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
//!   a cover of it, below that tenure or in it.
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
//! - Damage excuses an entry that is owed, up to the place of the activated tenure's
//!   first lookup that got a reply, whatever the reply says. A lookup that timed out, was
//!   cancelled or was dropped got none. Its place is ahead of its reply, and that of a live
//!   one ahead of the end of a live row of its tenure that read a later second.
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
//! Outside this judge: a delivery, so it knows no damage that a read of a payload unit
//! retires; a fact row, a close, a slot's release and rows of several clients.

use super::action::ActionKind;
use super::coverage::Cover;
use super::ids::{ClockSample, CutId, KeyId, Label, OpId, Tenure};
use super::outcome::{LoadCause, NoInformation, Outcome, VisibilityCause};
use super::row::Row;
use super::tenure::Place;
use std::cmp::Reverse;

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
pub(super) const FILL_CURRENT: &str = "an eviction while a fill is current";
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

/// A reading of the rows that they allow beside the one that the history is judged in. Where
/// the orders bear the history out and fail it in such a reading, the same rows fit a right
/// run and a wrong one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Doubt {
    /// An attempt without an answer landed though an entry of its own label had: a removal
    /// that no row records can have freed the label.
    Again,
    /// The same of a label with a binding, where the captures ahead of it hold that landing. "A
    /// binding makes the entry a member, and a load that leaves it out fails."
    Bound,
    /// A visibility end behind an earlier end in its tenure that a restore undid tells of that
    /// one.
    Notice,
    /// A recorded end that was open across an activation took hold behind it.
    Late,
    /// "What excuses a miss has to be able to lie ahead of it": a cover sent behind an answer of the
    /// tenure on the key is no reason that the tenure had left the entry out.
    Replied,
    /// An end by expiry read no second of a row of another key that answered behind it, or
    /// whose tenure no row records.
    Beside,
    /// A restore that can have read a damaged row unit or another one read the damaged one.
    Read,
    /// An attempt without an answer landed though the clock of a row of another key had reached
    /// its deadline. No order has that. Only [`memberships`] asks it: the account says unknown
    /// of an entry that would be a member so.
    Barred,
}

const DOUBTS: [Doubt; 5] = [
    Doubt::Again,
    Doubt::Notice,
    Doubt::Late,
    Doubt::Beside,
    Doubt::Read,
];

#[derive(Clone)]
struct Landing {
    label: Label,
    attempt: usize,
    version: Option<u64>,
    deadline: Option<u64>,
    tenure: usize,
    witness: bool,
    answered: bool,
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
    /// Each cover that took hold, and each attempt whose landing one of no named version took
    /// out, with whether the cover was acknowledged.
    covers: Vec<(Cover, bool)>,
    covered: Vec<(usize, bool)>,
    /// The latest second that an operation of the key read in this tenure, and each that a
    /// row of another key did, with that row's answer.
    own: u64,
    beside: Vec<(u32, u64)>,
    /// The labels that ended in this tenure and that it has not restored since.
    gone: Vec<Label>,
    /// The labels that an end took out in the current tenure, also where a restore undid it.
    removed: Vec<Label>,
    /// The landings that a cover sent behind an answer of this tenure took out.
    late: Vec<usize>,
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
    /// What the captures that stand ahead of every landing of their label say against the
    /// order: 0 where there is none, 1 where each is of another entry than the one that a
    /// binding is asked of, and 2 where one is its own, or any where no binding is asked.
    hollow: u8,
    /// The held captures whose entry their activation's retained set holds.
    members: Vec<usize>,
    /// Those that only effects of unknown outcome took out: "leaves the set only through a
    /// timed-out invalidation or replacement".
    unsure: Vec<usize>,
    faults: Vec<Fault>,
}

impl State {
    fn landing(&self, label: Label) -> Option<&Landing> {
        self.landings.iter().rfind(|landing| landing.label == label)
    }

    /// The last landing of each label.
    fn standing(&self) -> impl Iterator<Item = &Landing> {
        let last = |landing: &&Landing| {
            let of_it = self.landing(landing.label);
            of_it.is_some_and(|of| of.attempt == landing.attempt)
        };
        self.landings.iter().filter(last)
    }

    fn is_covered(&self, landing: &Landing) -> bool {
        self.is_covered_by(landing, &[true, false])
    }

    fn is_taken(&self, landing: &Landing) -> bool {
        self.is_covered(landing) && !self.late.contains(&landing.attempt)
    }

    /// Whether a cover whose answer is among `answered` covers `landing`.
    fn is_covered_by(&self, landing: &Landing, answered: &[bool]) -> bool {
        let mut covered = self.covered.iter().filter(|of| answered.contains(&of.1));
        let mut covers = self.covers.iter().filter(|of| answered.contains(&of.1));
        covered.any(|of| of.0 == landing.attempt) || covers.any(|of| names(of.0, landing.version))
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

fn names(cover: Cover, version: Option<u64>) -> bool {
    match cover {
        Cover::All => true,
        Cover::Range { lo, hi } => version.is_some_and(|version| lo <= version && version <= hi),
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
    doubt: Option<Doubt>,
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
            let next = || Tenure {
                g: last.g + 1,
                a: 0,
            };
            started.push(Started {
                at: instant(row),
                tenure: row.tenure.unwrap_or_else(next),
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
            doubt: None,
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
            let first = self.first_look(&|row| self.tag(row) == by);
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

    /// The instant by which a lookup that `counts` had taken place, if it got a reply,
    /// whatever that said. Such a lookup took place ahead of its own reply. "The seconds of one tenure
    /// are read from one clock that does not go back", so a live one took place as well ahead of
    /// the end of a row that read a later second there. No second places a recovered one.
    fn first_look(&self, counts: &dyn Fn(&Row) -> bool) -> Option<u32> {
        let looks = self.rows.iter().filter(|row| {
            row.kind == ActionKind::Lookup
                && counts(row)
                && (row.outcome).is_some_and(Outcome::is_answer)
        });
        let passed = looks.flat_map(|look| {
            let by = self.tag(look);
            let later = self.units.iter().filter(move |unit| {
                let read = look.sample().filter(|_| !look.evidence.is_recovery());
                let seconds = read.zip(unit.row.sample());
                unit.tenures == (by, by) && seconds.is_some_and(|(look, read)| look < read)
            });
            later.map(|unit| unit.to).chain([look.interval().1])
        });
        passed.min()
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

    /// The captures that answer for what a restore read: those of `standing`, or where it is
    /// taken to have read the damaged unit each one that no cover took out.
    fn answering(
        &self,
        state: &State,
        standing: Vec<(usize, Option<usize>)>,
    ) -> Vec<(usize, Option<usize>)> {
        if self.doubt != Some(Doubt::Read) {
            return standing;
        }
        let held = (self.held.iter().enumerate()).filter(|(_, held)| held.by == state.tenure);
        let held = held.map(|(number, _)| {
            let stood = state.captured.iter().find(|captured| captured.0 == number);
            (number, stood.and_then(|captured| captured.1))
        });
        let taken = |place: usize| state.is_covered(&state.landings[place]);
        held.filter(|of| !of.1.is_some_and(taken)).collect()
    }

    /// Whether damage excuses the omission of a held capture, where the activation is
    /// held to the captures of `owed`: a damage row that `counts`, behind it and at or below
    /// the activated tenure, on a unit that the capture names or on the whole volume. For a
    /// loss a row counts ahead of the place of each lookup that the tenure answered
    /// ([`first_look`](Self::first_look)). Damage that a refusal names is held to that bound
    /// wherever it is asked.
    ///
    /// The row units that a restore can have read are those of every capture of the
    /// entry in its cut ahead of the restoring tenure's activation. For each of them,
    /// were it the one read, some capture on it that the activation is held to has to
    /// be left with nothing that excuses it: no damage of its row unit behind the
    /// capture and behind the restore's start, and no damage of its payload unit, nor of
    /// the unit that a refusal names, behind the capture. Only then does the restore retire
    /// the damage ahead of it on
    /// those row units. One unit whose captures all stay excused leaves a doubt, and a
    /// doubt retires nothing. No restore retires damage of a payload unit.
    ///
    /// A restore undoes an end ahead of it in the order, so the activation is held to
    /// each capture ahead of the restore again. An end of a later tenure stands behind
    /// the restore, also where the restore answered behind that end: the captures that
    /// it took out answer for no unit, and so does one that a cover took out. The restore
    /// has to name the activation's cut. One
    /// of an earlier tenure counts only where it answered ahead of the activation, and
    /// one of the activated tenure counts whenever it answered.
    fn is_excused(
        &self,
        held: usize,
        owed: &[(usize, Option<usize>)],
        counts: &dyn Fn(&Row) -> bool,
    ) -> bool {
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
        let first = self.first_look(&|row| self.tag(row) == by);
        let refusals = self.of_load(by, ActionKind::LoadRefused);
        let refused = refusals.iter().map(|of| of.0).min();
        let damage: Vec<&Row> = (rows.iter())
            .filter(|row| {
                row.kind == ActionKind::Damaged
                    && row.records_event()
                    && self.tag(row) <= by
                    && counts(row)
            })
            .collect();
        let of_refusal = |row: &Row, behind: u32| {
            let named = |of: &(u32, &Row)| of.1.damaged_unit == row.damaged_unit;
            behind < instant(row)
                && row.damaged_unit.is_some()
                && refused.is_some_and(|refused| instant(row) < refused)
                && first.is_none_or(|first| instant(row) < first)
                && refusals.iter().any(named)
        };
        let surely = self.doubt == Some(Doubt::Read);
        let struck = |unit: u32, behind: u32| {
            (damage.iter()).any(|row| {
                let of_it = match row.damaged_unit {
                    Some(damaged) => damaged == unit,
                    None => !surely,
                };
                behind < instant(row) && of_it
            })
        };
        let retires = |restore: &Row, unit: u32, damaged: u32| {
            let (start, _) = restore.interval();
            let activated = self.started[self.tag(restore)].at;
            let record =
                |(row_unit, payload_unit): (u32, u32)| (row_unit, row_unit == payload_unit);
            let read: Vec<(u32, bool)> = (self.held.iter())
                .filter(|held| (held.by, held.label) == (by, label) && held.at < activated)
                .filter_map(|held| held.units.map(record))
                .collect();
            let leaves_one = |&read: &(u32, bool)| {
                (owed.iter().map(|&(number, _)| &self.held[number])).any(|other| {
                    other.label == label
                        && other.units.is_some_and(|(row_unit, payload_unit)| {
                            record((row_unit, payload_unit)) == read
                                && !struck(row_unit, other.at.max(start))
                                && !struck(
                                    payload_unit,
                                    if surely && row_unit == payload_unit {
                                        other.at.max(start)
                                    } else {
                                        other.at
                                    },
                                )
                                && (surely || !damage.iter().any(|row| of_refusal(row, other.at)))
                        })
                })
            };
            let read_it = read.contains(&(unit, false)) || (surely && read.contains(&(unit, true)));
            damaged < start && read_it && read.iter().all(leaves_one)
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
                    let stays = || !retired(unit, instant(row));
                    (unit == payload_unit && (!surely || unit != row_unit || stays()))
                        || (unit == row_unit && stays())
                })
            };
            of_refusal(row, at) || (at < instant(row) && row.damaged_unit.is_none_or(of_its_units))
        })
    }

    /// Takes the rows in the reading of `doubt`. In that of [`Doubt::Late`] each end stands
    /// behind the last activation that it was open across.
    fn read_as(&mut self, doubt: Option<Doubt>) {
        self.doubt = doubt;
        for unit in self.units.iter_mut().filter(|unit| unit.what == What::End) {
            let (from, to) = unit.row.interval();
            let starts = self.started.iter().map(|start| start.at);
            let across = starts.filter(|&at| from < at && at < to).max();
            let late = across.filter(|_| doubt == Some(Doubt::Late));
            unit.from = late.map_or(from, |at| at + 1);
        }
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

    /// What every order of the key gives.
    fn tally(&self) -> Tally {
        let mut tally = Tally::default();
        let mut placed = vec![None; self.units.len()];
        self.place(&mut placed, &State::default(), &mut tally);
        tally
    }

    fn place(&self, placed: &mut Vec<Option<usize>>, state: &State, tally: &mut Tally) {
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
        state.own = 0;
        state.beside.clear();
        for (_, _, revoked) in &mut state.fills {
            revoked.push(Cover::All);
        }
        state.gone.clear();
        state.removed.clear();
        state.late.clear();
        state.passed.clear();
        state.restored.clear();
        state.refused.clear();
        state.resumed = false;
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
        let first = self.first_look(&|row| self.tag(row) == state.tenure);
        let counts =
            |row: &Row| first.is_none_or(|first| row.responded.map_or(0, |at| at.0) < first);
        let taken = |place: Option<usize>| {
            place.is_some_and(|place| state.is_taken(&state.landings[place]))
        };
        let standing = owed.iter().copied().filter(|of| !taken(of.1));
        let standing: Vec<_> = standing.collect();
        let standing = self.answering(state, standing);
        for (number, held) in self.held.iter().enumerate() {
            if held.by == state.tenure && self.is_unsure(state, number, held) {
                state.unsure.push(number);
            }
        }
        for &(number, place) in &owed {
            let held = &self.held[number];
            let landing = place.map(|place| &state.landings[place]);
            let taken = landing.is_some_and(|landing| state.is_taken(landing));
            if state.restored.contains(&held.label) || !(taken || state.unsure.contains(&number)) {
                state.members.push(number);
            }
            if state.restored.contains(&held.label)
                || taken
                || self.is_excused(number, &standing, &counts)
            {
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
            state.faults.push(fault);
        }
    }

    /// Whether the entry of a held capture of this tenure's cut is out, and no acknowledged
    /// effect, no recorded end and no witness took it out.
    fn is_unsure(&self, state: &State, number: usize, held: &Held) -> bool {
        let stood = state.captured.iter().find(|captured| captured.0 == number);
        let stood = stood.and_then(|captured| captured.1);
        // A capture ahead of every landing holds the one that came behind.
        let behind = || (state.landings.iter()).rposition(|landing| landing.label == held.label);
        let Some(place) = stood.or_else(behind) else {
            return false;
        };
        let landing = &state.landings[place];
        let restored = state.restored.contains(&held.label);
        let later = state.landings[place + 1..].iter();
        let mut later = later.filter(|other| other.tenure < state.tenure).peekable();
        let covered = |answered: &[bool]| !restored && state.is_covered_by(landing, answered);
        let superseded = later.peek().is_some();
        (superseded || covered(&[false]))
            && !((landing.witness && stood.is_some())
                || state.ended.contains(&number)
                || covered(&[true])
                || later.any(|other| other.answered))
    }

    /// The states that `unit` may leave where it takes effect next.
    fn take(&self, unit: &Unit<'_>, before: &State) -> Vec<State> {
        let row = unit.row;
        let mut state = before.clone();
        let second = row.sample().unwrap_or(0);
        if row.key() == Some(self.key) || self.doubt != Some(Doubt::Barred) {
            state.second = state.second.max(second);
        }
        if row.key() != Some(self.key) {
            let recorded = unit.tenures.0 == unit.tenures.1;
            let answered = if recorded { unit.to } else { u32::MAX };
            state.beside.push((answered, second));
        } else {
            state.own = state.own.max(second);
        }
        match (unit.what, row.label) {
            (What::Fill, Some(label)) => state.fills.push((row.op, label, Vec::new())),
            (What::Publication, Some(label)) => return self.publish(unit, label, state),
            (What::Invalidation, _) => {
                let mut covered = state.clone();
                let answered = !unanswered(row);
                let present = covered.landings.iter().map(|landing| landing.attempt);
                match row.covers {
                    None => covered
                        .covered
                        .extend(present.map(|attempt| (attempt, answered))),
                    Some(cover) => covered.covers.push((cover, answered)),
                }
                let replied = self.first_look(&|look| {
                    let of_key = [look.key(), look.acquired_key()].contains(&Some(self.key));
                    of_key && !look.evidence.is_recovery() && self.tag(look) == state.tenure
                });
                let behind = replied.is_some_and(|replied| replied < unit.from);
                let twice = |label: Label| {
                    let publications = self
                        .units
                        .iter()
                        .filter(|unit| unit.what == What::Publication);
                    publications
                        .filter(|unit| unit.row.label == Some(label))
                        .count()
                        > 1
                };
                if behind && self.doubt == Some(Doubt::Replied) {
                    let landings = state.landings.iter();
                    let newly = landings.filter(|of| {
                        !state.is_covered(of) && covered.is_covered(of) && twice(of.label)
                    });
                    let newly: Vec<usize> = newly.map(|landing| landing.attempt).collect();
                    covered.late.extend(newly);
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
                    (state.landings.iter()).rposition(|landing| row.label == Some(landing.label));
                let is_held =
                    |&held: &usize| row.responded.map(|at| at.0) == Some(self.held[held].at);
                let asked = (self.spared.as_ref()).is_none_or(|of| row.label == Some(of.0));
                let hollow = u8::from(stood.is_none()) + u8::from(stood.is_none() && asked);
                state.hollow = state.hollow.max(hollow);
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
        let again = unanswered(row) && self.lands_again(label, &state);
        let fill = (state.fills.iter()).position(|fill| (fill.0, fill.1) == (row.op, label));
        let fill = fill.map(|fill| state.fills.remove(fill));
        let revoked = (fill.iter())
            .any(|(_, _, revoked)| revoked.iter().any(|&cover| names(cover, row.version)));
        let refusal = if row.clock == Some(ClockSample::Unavailable) {
            Some(UNSAMPLED)
        } else if revoked {
            Some(REVOKED)
        } else if fill.is_none() {
            Some(UNFILLED)
        } else if state.landing(label).is_some() && !again {
            Some(TWICE)
        } else {
            lapsed(row.deadline, state.second).then_some(LATE_PUBLICATION)
        };
        let answered = row.outcome == Some(Outcome::Acknowledged);
        if answered && refusal.is_some() {
            state.fail_by(refusal.map(|text| (text, 1)), unit);
            return vec![state];
        }
        let barred =
            state.seen.contains(&label) && self.drops_of(&state, label).is_empty() && !again;
        let lands = unanswered(row) && !barred;
        if !answered && (!lands || refusal.is_some()) {
            return vec![state];
        }
        let of_it = self.spared.as_ref().is_some_and(|of| of.0 == label);
        if of_it && state.settled.iter().any(|&cover| names(cover, row.version)) {
            return if answered { Vec::new() } else { vec![state] };
        }
        let mut landed = state.clone();
        if again && self.doubt == Some(Doubt::Bound) {
            // The cut of a tenure to come can hold this landing, and so can what this one owes.
            let place = Some(landed.landings.len());
            let of_it = |&number: &usize| {
                let owes = state.owed.iter().any(|of| of.0 == number);
                let held = &self.held[number];
                held.label == label
                    && !state.ended.contains(&number)
                    && (owes || held.by > state.tenure)
            };
            let captured = landed.captured.iter_mut().chain(&mut landed.owed);
            for (_, stood) in captured.filter(|of| of_it(&of.0) && of.1.is_some()) {
                *stood = place;
            }
        } else if again {
            // A removal that no row records freed the label, and took the captured copy out. A
            // later notice may tell of it.
            landed.removed.push(label);
            self.mark(&mut landed, label, true);
        }
        landed.landings.push(Landing {
            label,
            attempt: (self.units.iter())
                .position(|other| std::ptr::eq(other.row, row))
                .unwrap_or(0),
            version: row.version,
            deadline: row.deadline,
            tenure: state.tenure,
            witness: row.provider.is_some(),
            answered,
        });
        landed.gone.retain(|&gone| gone != label || !again);
        landed.obtained.push(label);
        let drops = self.drops_of(&landed, label).into_iter();
        landed.kept.extend(drops.map(|drop| (drop, label)));
        if answered {
            vec![landed]
        } else {
            vec![state, landed]
        }
    }

    /// Whether an attempt of `label` can land though one of its entries had, where that
    /// reading is asked. "An acknowledged publication of the label refuses every cancelled or
    /// timed-out publication of it, in whichever tenure."
    fn lands_again(&self, label: Label, state: &State) -> bool {
        let of_it = || self.rows.iter().filter(|row| row.label == Some(label));
        let publishes = |row: &&Row| matches!(row.kind, ActionKind::Publish | ActionKind::Replace);
        let asked = match self.doubt {
            Some(Doubt::Again) => true,
            Some(Doubt::Bound) => {
                let spared = self.spared.as_ref().is_some_and(|of| of.0 == label);
                spared || of_it().any(Row::is_binding)
            }
            _ => false,
        };
        asked && of_it().filter(publishes).all(unanswered) && state.landing(label).is_some()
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
            if !selects && covered && !state.is_covered_by(&landing, &[true]) {
                self.mark(state, label, true);
            }
            return state.fail_by(selects.then_some((text, 2)), unit);
        }
        let notice = matches!(self.doubt, Some(Doubt::Notice | Doubt::Again))
            && row.kind == ActionKind::VisibilityEnded;
        if notice && state.removed.contains(&label) {
            return;
        }
        let eviction = row.is_logical_eviction();
        let current = |fill: &(OpId, Label, Vec<Cover>)| !fill.2.contains(&Cover::All);
        let answered = state.beside.iter().filter(|read| read.0 < unit.to);
        let second = match self.doubt {
            Some(Doubt::Beside) => answered.fold(state.own, |second, read| second.max(read.1)),
            Some(Doubt::Barred) => {
                let read = state.beside.iter().map(|read| read.1);
                read.fold(state.second, u64::max)
            }
            _ => state.second,
        };
        let early = landing.tenure == state.tenure && !lapsed(landing.deadline, second);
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
        if self.doubt == Some(Doubt::Notice) {
            state.removed.push(label);
        }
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

/// What the orders with one number of [`State::hollow`] keep.
struct Kept {
    hollow: u8,
    /// The members in every one of them, and in some.
    always: Vec<usize>,
    ever: Vec<usize>,
    /// The members of each one.
    each: Vec<Vec<usize>>,
    /// For each attempt that landed a label without the witness, the members in every one of
    /// them that it landed in.
    under: Vec<(Label, usize, Vec<usize>)>,
}

/// What the orders gave so far.
#[derive(Default)]
struct Tally {
    /// The first fault of the order that gets furthest: among the orders that
    /// keep each rule of the key model, and among all. Of two orders that fail at one
    /// operation by two rules the rules' texts decide, and no storage order does.
    legal: Option<Fault>,
    any: Option<Fault>,
    passes: bool,
    /// The fewest assumed holds of an order that keeps each rule of the key model. The
    /// orders that assume more count for nothing.
    fewest: Option<usize>,
    /// Of the orders that break no rule but by a loss, those with the least [`State::hollow`]:
    /// what they keep.
    members: Option<Kept>,
    /// The landings of the orders that break no rule.
    borne: Vec<(Label, Option<usize>)>,
    /// The lost entries of the orders that lose entries and break no other rule.
    doubts: Vec<Fault>,
}

impl Tally {
    /// Counts the members of `order`, which breaks no rule but by a loss. A capture shows
    /// that its label landed, so an order in which one stands ahead of every landing counts
    /// only where no order has fewer grounds against it ([`State::hollow`]).
    fn keep(&mut self, order: &State) {
        if self
            .members
            .as_ref()
            .is_none_or(|of| order.hollow < of.hollow)
        {
            self.members = Some(Kept {
                hollow: order.hollow,
                always: order.members.clone(),
                ever: Vec::new(),
                each: Vec::new(),
                under: Vec::new(),
            });
        }
        let counts = |of: &&mut Kept| of.hollow == order.hollow;
        if let Some(kept) = self.members.as_mut().filter(counts) {
            kept.always.retain(|member| order.members.contains(member));
            kept.ever.extend(&order.members);
            if !kept.each.contains(&order.members) {
                kept.each.push(order.members.clone());
            }
            kept.ever.extend(&order.unsure);
            for landing in order.standing().filter(|landing| !landing.witness) {
                let of = (landing.label, landing.attempt);
                match kept.under.iter_mut().find(|under| (under.0, under.1) == of) {
                    Some(under) => under.2.retain(|member| order.members.contains(member)),
                    None => kept.under.push((of.0, of.1, order.members.clone())),
                }
            }
        }
    }

    fn count(&mut self, order: State) {
        let at = |fault: &Fault| (fault.at, Reverse(fault.text));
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
            let landings = order.standing();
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
/// invalidations of `spared` newly covers the entry of its label or lands ahead of it over its
/// version. Each of those may still have landed for another version. `None` where no order is
/// left, and with `spared` also where each one left has a capture of that label ahead of every
/// landing of it: a binding speaks of an entry that landed. An entry of that label which each
/// order keeps where one attempt landed it is a member in each: the cut may hold that landing.
/// With no `spared`, what is a member
/// in some order of another reading that bears the key out ([`Doubt`]) is one in some.
pub(super) fn memberships(
    rows: &[Row],
    key: KeyId,
    spared: Option<(Label, Vec<OpId>)>,
) -> Option<Vec<Membership>> {
    let mut judge = Judge::of(rows, key);
    let binds = spared.is_some();
    let bound = spared.as_ref().map(|of| of.0);
    judge.spared = spared;
    let mut told = |doubt| {
        judge.read_as(doubt);
        let tally = judge.tally();
        let bears_out = tally.passes;
        let kept = tally.members.filter(|of| !(binds && of.hollow == 2));
        kept.map(|mut kept| {
            let under = kept.under.into_iter().filter(|of| Some(of.0) == bound);
            kept.always.extend(under.flat_map(|of| of.2));
            (bears_out, kept.always, kept.ever)
        })
    };
    let (_, always, mut ever) = told(binds.then_some(Doubt::Bound))?;
    let readings = DOUBTS.into_iter().chain([Doubt::Bound]);
    for doubt in readings.filter(|_| !binds) {
        ever.extend(
            told(Some(doubt))
                .into_iter()
                .filter(|of| of.0)
                .flat_map(|of| of.2),
        );
    }
    if !binds {
        ever.extend(told(Some(Doubt::Barred)).into_iter().flat_map(|of| of.2));
    }
    let held = judge.held.iter().enumerate();
    let members = held.map(|(number, held)| Membership {
        by: held.by,
        at: held.at,
        always: always.contains(&number),
        ever: ever.contains(&number),
    });
    Some(members.collect())
}

/// Whether the capture that answered at `at` left the retained set of activation `by` through a
/// cancelled or timed-out effect alone, by the older sentence: "with every such cancelled or
/// timed-out row removed, the set keeps" it. A publication of its own label stays among the rows
/// and keeps the entry from wherever it stands. Of the ends, an expiry or an eviction between the
/// capture and the activation alone takes it out.
pub(super) fn was_open(rows: &[Row], key: KeyId, (by, at): (usize, u32)) -> bool {
    let judge = Judge::of(rows, key);
    let start = judge.started[by].at;
    let captured = judge
        .held
        .iter()
        .find(|held| (held.by, held.at) == (by, at));
    let label = captured.expect("a captured entry").label;
    let of_key = |row: &Row| row.key() == Some(key);
    let attempt = |row: &Row| {
        let publishes = matches!(row.kind, ActionKind::Publish | ActionKind::Replace);
        publishes && of_key(row) && row.label == Some(label)
    };
    let of_cut = |row: &Row| {
        let publishes = matches!(row.kind, ActionKind::Publish | ActionKind::Replace);
        publishes
            && rows.iter().any(|of| {
                let held = of.kind == ActionKind::Captured && of.cut == judge.started[by].cut;
                let ahead = of.records_event() && of.interval().1 < start;
                held && ahead && (of.key(), of.label) == (row.key(), row.label)
            })
    };
    let leaves = |row: &Row| unanswered(row) && !of_cut(row);
    let ends = |row: &Row| {
        let end = matches!(
            row.kind,
            ActionKind::Expire | ActionKind::Evict | ActionKind::VisibilityEnded
        );
        end && of_key(row)
    };
    let gone = |row: &Row| {
        let for_good = row.kind != ActionKind::VisibilityEnded
            || matches!(
                row.cause,
                Some(VisibilityCause::Expiry | VisibilityCause::Eviction)
            );
        let to = row.interval().1;
        ends(row)
            && row.label == Some(label)
            && for_good
            && row.records_event()
            && at < to
            && to < start
    };
    let bars = rows.iter().any(|row| attempt(row) && unanswered(row));
    let speaks = |row: &Row| leaves(row) && (of_key(row) || (bars && row.sample().is_some()));
    let attempts = || judge.units.iter().filter(|unit| attempt(unit.row));
    let owed = attempts().any(|unit| unit.row.provider.is_none());
    if !owed || !rows.iter().any(speaks) || rows.iter().any(gone) {
        return false;
    }
    let seen = |row: &&Row| {
        let uses = row.kind == ActionKind::Lookup && row.acquired_key() == Some(key);
        !(uses && row.outcome != Some(Outcome::Missing)) && !ends(row)
    };
    let mut all: Vec<Row> = rows.iter().filter(seen).cloned().collect();
    for row in all.iter_mut().filter(|row| of_key(row) && leaves(row)) {
        row.clock = None;
    }
    let answered: Vec<Row> = all.iter().filter(|row| !leaves(row)).cloned().collect();
    let holds = |rows: &[Row]| {
        let members = memberships(rows, key, Some((label, Vec::new())))?;
        let of = members.iter().find(|of| (of.by, of.at) == (by, at));
        Some(of.is_some_and(|of| of.always))
    };
    let settled = attempts().any(|unit| {
        let witnessed = unit.row.provider.is_some() && unit.tenures.0 < by;
        !unanswered(unit.row) || witnessed
    });
    let later = attempts().any(|unit| {
        let names = |row: &Row| {
            let covers = match row.covers {
                Some(cover) => cover.contains(unit.row.version),
                None => unit.from < row.interval().1,
            };
            row.kind == ActionKind::Invalidate && of_key(row) && !unanswered(row) && covers
        };
        !settled && unit.tenures.1 >= by && !rows.iter().any(names)
    });
    (holds(&all) != Some(true)) && (holds(&answered) != Some(false) || later)
}

/// The members of each order of `key` that breaks no rule but by a loss, each as the activation
/// that claims it and the answer of its capture. "Where every order leaves some member unserved
/// and unexcused, the account fails, whichever member it is."
pub(super) fn of_each_order(rows: &[Row], key: KeyId) -> Vec<Vec<(usize, u32)>> {
    let judge = Judge::of(rows, key);
    let each = judge.tally().members.map_or_else(Vec::new, |of| of.each);
    let named = |&number: &usize| (judge.held[number].by, judge.held[number].at);
    let set = |set: &Vec<usize>| set.iter().map(named).collect();
    each.iter().map(set).collect()
}

/// Whether damage accounts for an entry that activation `by` claims, captured at `at`, and that
/// no delivery served: the account's rule, beside the `members` of the same activation. It
/// is the rule of a loss with another bound. "The bound is the member's own key's lookup", a
/// live one at or above the tenure behind its activation, or that of any key "when that one
/// was never looked up". And "a damage row that names no unit" excuses nothing.
///
/// Where `surely`, a restore that can have read the damaged unit did, and each capture of the
/// cut answers for it.
///
/// It is written from the same sentences as the account's own rule, so a comparison of the
/// two does not hold that rule by itself. The cases of the account with a due word do.
pub(super) fn excuses(
    rows: &[Row],
    key: KeyId,
    (by, at): (usize, u32),
    members: &[(usize, u32)],
    surely: bool,
) -> bool {
    let mut judge = Judge::of(rows, key);
    judge.doubt = surely.then_some(Doubt::Read);
    let number = |of: &(usize, u32)| {
        let mut held = judge.held.iter();
        held.position(|held| (held.by, held.at) == *of)
    };
    let owed = members.iter().filter(|of| of.0 == by).filter_map(number);
    let owed = owed.map(|number| (number, None));
    let all = (0..judge.held.len()).filter(|&number| judge.held[number].by == by);
    let owed: Vec<_> = if surely {
        all.map(|number| (number, None)).collect()
    } else {
        owed.collect()
    };
    let instant = |row: &Row| row.responded.map_or(0, |at| at.0);
    let since = |row: &Row| {
        !row.evidence.is_recovery()
            && judge.tag(row) >= by
            && instant(row) > judge.started[by].at
            && row.outcome.is_some_and(Outcome::is_answer)
    };
    let of_key = |row: &Row| row.key() == Some(key) || row.acquired_key() == Some(key);
    let mut lookups = rows.iter().filter(|row| row.kind == ActionKind::Lookup);
    let looked_up = lookups.any(|row| since(row) && of_key(row));
    let first = judge.first_look(&|row| since(row) && (!looked_up || of_key(row)));
    let counts =
        |row: &Row| row.damaged_unit.is_some() && first.is_none_or(|first| instant(row) < first);
    number(&(by, at)).is_some_and(|number| judge.is_excused(number, &owed, &counts))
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
/// judged where no key is as well.
pub(super) fn judged(rows: &[Row], keys: &[KeyId]) -> Option<Fault> {
    let start = Judge::of(rows, KeyId(0)).forbidden_start();
    let key = keys.iter().find_map(|&key| definition(rows, key));
    let faults = start.into_iter().chain(key);
    faults.min_by_key(|fault| fault.at.0)
}

/// The rule that the legal orders of `key`'s operations among `rows` break, with
/// the row that breaks it, or `None` where they bear the history out.
pub(super) fn definition(rows: &[Row], key: KeyId) -> Option<Fault> {
    let bound = rows
        .iter()
        .any(|row| row.is_binding() && row.key() == Some(key));
    let readings = [None, bound.then_some(Doubt::Bound), Some(Doubt::Replied)];
    (readings.into_iter()).find_map(|reading| in_reading(rows, key, reading))
}

/// Whether the orders of some key of `keys` bear it out and fail it in another reading of the
/// same rows.
pub(super) fn is_doubted(rows: &[Row], keys: &[KeyId]) -> bool {
    let counts =
        |doubt, fault: &Fault| doubt != Some(Doubt::Late) || [LOST, STALE].contains(&fault.text);
    let fails =
        |key: KeyId, doubt| in_reading(rows, key, doubt).is_some_and(|fault| counts(doubt, &fault));
    (keys.iter())
        .any(|&key| !fails(key, None) && DOUBTS.iter().any(|&doubt| fails(key, Some(doubt))))
}

fn in_reading(rows: &[Row], key: KeyId, doubt: Option<Doubt>) -> Option<Fault> {
    let mut judge = Judge::of(rows, key);
    judge.read_as(doubt);
    let mut tally = judge.tally();
    if doubt == Some(Doubt::Late) {
        // An order that breaks a rule of the key model shows no late end.
        tally.any = None;
    }
    let first = rows.iter().min_by_key(|row| row.interval());
    let first = first.map(|row| (row.op, row.kind));
    tally.answer(first.unwrap_or((OpId(0), ActionKind::Restart)))
}
