//! The legal orders of one key across host loss. [`Orders`] searches the key's
//! operations and the captures of its labels for one order that breaks no rule
//! of the key model and none of a retained set; the
//! [retention module](super::retention) states those rules in words. The search
//! is the key search's own ([`explore`]), over a state that holds the key's
//! mapping and what each activation reads of the order so far.

use std::cell::RefCell;
use std::ops::ControlFlow;

use super::action::ActionKind;
use super::bounds::{MAX_LABELS_PER_KEY, SEARCH_BOUND, SearchBudget};
use super::candidates::constraints;
use super::coverage::Cover;
use super::ids::{ClockSample, CutId, KeyId, Label, OpId, Ordinal, Tenure};
use super::key_model::{KeyState, Transition};
use super::ledger::EXCLUSION_REVIVED;
use super::obligation::Obligation;
use super::outcome::Outcome;
use super::retention::{excused, precedes};
use super::row::Row;
use super::search::{Constraint, Mapping, REGRESSED, explore};
use super::tenure::{ActivationLog, Place};
use super::verdict::{Inconclusive, RuleText, Violation};

const LABELS: usize = MAX_LABELS_PER_KEY;

/// The operations and the activations that a mask has places for.
const WIDTH: usize = u128::BITS as usize;

/// A captured entry that one activation from its cut is judged on.
#[derive(Debug, Clone, Copy)]
pub(super) struct Claim<'r> {
    /// The activation, by its place in the log.
    pub(super) activation: usize,
    pub(super) entry: &'r Row,
    /// Whether the activated tenure restored the entry from the cut, and whether
    /// recorded damage accounts for its loss beside every capture of the cut.
    pub(super) restored: bool,
    pub(super) excused: bool,
    /// Whether the damage accounts for it also where what nobody can tell speaks against the
    /// excuse ([`Doubt::Read`]).
    pub(super) surely: bool,
}

/// A reading of the rows that they allow beside the one that the orders are judged in. A
/// history that fails in it has no pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Doubt {
    /// An attempt of unknown outcome landed though an entry of its label had. A removal that no
    /// row records may have freed the label, so a hit or an end of the first landing says
    /// nothing of the second.
    Again,
    /// An attempt of a label with a binding landed in the same way, and the captures ahead of it
    /// hold it. A binding makes the entry a member, whichever attempt gave it, so an entry lost
    /// in this reading is lost.
    Bound,
    /// A visibility end behind an earlier removal in its tenure that a restore undid tells of
    /// that one, and the restored copy stands.
    Notice,
    /// A recorded end that was open across an activation took hold behind it.
    Late,
    /// An answer of the activated tenure on the key shows that its load had left the entry out,
    /// so a cover that was sent behind that answer excuses nothing. An entry lost in this reading
    /// is lost.
    Replied,
    /// An end by expiry read no sample that was still open at its answer, and none that no
    /// row places.
    Beside,
    /// A restore that can have read a damaged row unit or another one read the damaged one,
    /// and the sample of a recovered lookup orders a delivery behind the damage.
    Read,
    /// An attempt of unknown outcome landed though a clock of another key's row had reached its
    /// deadline ahead of it. No order has that, by [`landings`](super::candidates::landings).
    /// The account gives no word on what it would change all the same, and no more than that.
    Barred,
    /// Each sample that two tenures could hold was read wherever an end asks for it, and keeps
    /// no attempt from landing. Every order that some place of the samples allows is one here.
    /// So a key with no order here has none, and one that has an order proves nothing.
    Wherever,
}

/// A drop of `cut` by the tenure that had activated from it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Dropped {
    pub(super) tenure: Tenure,
    pub(super) cut: CutId,
    pub(super) at: Ordinal,
}

/// A claim with its label and its capture, by their places.
#[derive(Debug, Clone, Copy)]
struct Placed<'r> {
    claim: Claim<'r>,
    label: usize,
    capture: usize,
}

/// A rule of a retained set that an order breaks. Of two that stand at one row
/// the greater one names the failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Broken {
    Revived,
    Uncaptured,
    LiveOnly,
    Stale,
    Lost,
}

impl Broken {
    const fn rule(self) -> RuleText {
        match self {
            Self::Revived => rule!(EXCLUSION_REVIVED),
            Self::Uncaptured => rule!("a recovery restored an entry its cut never captured"),
            Self::LiveOnly => rule!("a recovery restored a live-only entry"),
            Self::Stale => {
                rule!("a recovery-time stale refusal stood in for a recorded eviction")
            }
            Self::Lost => {
                rule!("a retained entry outside every damage set was lost on host loss")
            }
        }
    }
}

/// A broken rule with the response ordinal of the row that breaks it, which is
/// the activation's for a loss, and the operation that it names.
type Fault = (u32, u8, Broken);

/// What one order keeps beside the key's mapping. Labels, activations and
/// operations stand by their places in [`Orders`], and a set of operations is a
/// mask of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
struct Order {
    key: KeyState,
    /// The publication that landed each label, and the label that landed last.
    landed: [Option<u8>; LABELS],
    latest: Option<u8>,
    /// The captures that stand ahead of every landing of their label.
    hollow: u128,
    /// For each activation to come, the captures whose entry an end took out ahead
    /// of it; and the activations that the order stands behind in this tenure.
    ended: Vec<u128>,
    passed: u128,
    /// Whether the tenure restored an entry of the key from its cut; and for each
    /// label whose entry it evicted ahead of its first restore, whether no restore of
    /// another key can stand ahead of that eviction.
    opened: bool,
    refused: [Option<bool>; LABELS],
    /// The labels that a landing or a restore supplied in the tenure, and the
    /// captures that hold their entry since its drop. Both are read for a label
    /// of a dropped cut alone.
    supplied: [bool; LABELS],
    carried: u128,
    /// The settled invalidations that landed ahead of a publication which they would cover
    /// ([`Spared`]).
    settled: u128,
    /// The labels that a landing or any restore made resident in the tenure since
    /// their last end, and the ends and expired lookups of a label of a dropped cut
    /// that the tenure held by no row.
    resident: [bool; LABELS],
    assumed: u8,
    /// For each activation entered so far, the captures whose entry its retained
    /// set holds.
    members: Vec<u128>,
    /// The captures whose entry only effects of unknown outcome took out of each set, and the
    /// labels whose entry only such an invalidation covers.
    unsure: Vec<u128>,
    loosely: [bool; LABELS],
    /// Whether an end took the label out in the current tenure, or a removal that no row
    /// records did, where a later notice may tell of it ([`Doubt::Notice`], [`Doubt::Again`]).
    removed: [bool; LABELS],
    /// The labels whose entry a cover took out that was sent behind an answer of the current tenure
    /// on the key ([`Doubt::Replied`]).
    late: [bool; LABELS],
    /// The broken rule whose row answered first, the first loss of each label's
    /// entry, and whether the order breaks another rule than by a loss.
    first: Option<Fault>,
    lost: [Option<Fault>; LABELS],
    other: bool,
}

impl Order {
    /// The number of members over every activation.
    fn count(&self) -> u32 {
        self.members.iter().map(|held| held.count_ones()).sum()
    }

    /// The ends of each activation behind the one at `index` that the order is still
    /// ahead of.
    fn ahead(&mut self, index: usize) -> impl Iterator<Item = (usize, &mut u128)> {
        let passed = self.passed;
        let later = self.ended.iter_mut().enumerate().skip(index + 1);
        later.filter(move |(at, _)| passed & (1 << at) == 0)
    }

    fn breaks(&mut self, fault: Fault) {
        let ahead = |first: Fault| (fault.0, fault.2) < (first.0, first.2);
        if self.first.is_none_or(ahead) {
            self.first = Some(fault);
        }
    }
}

impl Mapping for Order {
    fn key(&self) -> &KeyState {
        &self.key
    }

    fn with_key(self, key: KeyState) -> Self {
        Self { key, ..self }
    }
}

/// The first failure of an order that the key model refuses: its row's ordinal, the
/// operation that it names, and the rule.
type Refusal = (u32, u8, RuleText);

/// What the orders keep whose captures say the least against them ([`Word::keep`]).
#[derive(Default)]
struct Members {
    /// What the captures say against each of these orders.
    hollow: u8,
    /// The members in every one of them, and in some. An entry that only effects of unknown
    /// outcome took out counts as one in some: the account gives no word on it.
    always: Vec<u128>,
    ever: Vec<u128>,
    /// The members of each of them, without an order that keeps all that another one does.
    each: Vec<Vec<u128>>,
    /// For each publication without the witness that landed the spared entry, the members in
    /// every one of them that it landed in.
    under: Vec<(u8, Vec<u128>)>,
}

/// Adds `set` to `sets`, which hold no set that holds all of another one.
fn least<T: Clone>(sets: &mut Vec<Vec<T>>, set: &[T], within: impl Fn(&[T], &[T]) -> bool) {
    if !sets.iter().any(|of| within(of, set)) {
        sets.retain(|of| !within(set, of));
        sets.push(set.to_vec());
    }
}

/// What the orders of a key say together.
#[derive(Default)]
struct Word {
    /// The fewest holds that an order of the key assumes. The orders that assume more
    /// count for nothing.
    assumed: Option<u8>,
    /// The publications that landed in the orders that break no rule, and the count of
    /// members in the first of them.
    clean: Option<(u128, u32)>,
    /// What the orders that break no rule but by a loss keep.
    members: Option<Members>,
    /// The publications whose entry an order loses that breaks no other rule. A capture
    /// that stands ahead of every landing holds no publication's entry.
    lost: Vec<(u8, Fault)>,
    /// The last first fault of an order that the key model admits, and the last
    /// refusal. Of two refusals at one row, the one whose label landed counts as the
    /// later.
    broken: Option<Fault>,
    refused: Option<(Refusal, Option<bool>)>,
}

impl Word {
    /// Counts the members of `order`. A capture shows that its label landed, so an order
    /// in which one holds nothing counts only where no order has less against it: 0 where
    /// each capture holds an entry, 1 where one that is not `asked` holds none, and 2 where
    /// one that is `asked` does. `landing` is the publication that landed the spared entry.
    fn keep(&mut self, order: &Order, asked: u128, landing: Option<u8>) {
        let hollow = u8::from(order.hollow != 0) + u8::from(order.hollow & asked != 0);
        if self.members.as_ref().is_none_or(|of| hollow < of.hollow) {
            self.members = Some(Members {
                hollow,
                always: order.members.clone(),
                ever: order.members.clone(),
                each: Vec::new(),
                under: Vec::new(),
            });
        }
        let unsure = |index: usize| order.unsure.get(index).copied().unwrap_or(0);
        let Some(members) = self.members.as_mut().filter(|of| of.hollow == hollow) else {
            return;
        };
        for (index, held) in order.members.iter().enumerate() {
            members.always[index] &= held;
            members.ever[index] |= held | unsure(index);
        }
        least(&mut members.each, &order.members, |few, all| {
            few.iter().zip(all).all(|(few, all)| few & !all == 0)
        });
        let Some(landing) = landing else { return };
        match members.under.iter_mut().find(|of| of.0 == landing) {
            Some((_, under)) => {
                let both = under.iter_mut().zip(&order.members);
                both.for_each(|(under, held)| *under &= held);
            }
            None => members.under.push((landing, order.members.clone())),
        }
    }
}

/// What the counted drops of the cuts that hold a label say of it. Each of them asks
/// anew where a later tenure has the label from.
#[derive(Debug, Clone, Copy)]
struct GivenUp {
    /// The tenure of the first drop: the label is given up in each one above it.
    tenure: Tenure,
    /// The label's captures ahead of every drop.
    ahead: u128,
    /// The captures behind a drop in a tenure that does not stand above it. What such a
    /// tenure holds it got ahead of that drop, so its capture hands nothing on.
    behind: u128,
}

/// An end by expiry at a second that it can have read.
#[derive(Debug, Clone)]
struct Reading {
    /// The operations that come ahead of the row that read the second, and that row
    /// where it is one: the end reads it behind them alone.
    ahead: u128,
    end: Row,
}

/// The entry of `label`, which no effect of `settled` covered: each of those may have
/// landed for the key's other versions. Where an end is `reporting`, only the orders count in
/// which it finds the entry out.
#[derive(Debug, Clone, Copy)]
struct Spared {
    label: usize,
    settled: u128,
    reporting: Option<usize>,
}

/// What one activation reads of the key's operations.
struct Bounds<'r> {
    claims: Vec<Placed<'r>>,
    /// The operations of the activated tenure that stand behind a restore of another
    /// key's entry from its cut, and those that stand ahead of each such restore.
    opened: u128,
    unopened: u128,
}

/// One key's operations and captures with what each activation reads of them.
pub(super) struct Orders<'r, 'l> {
    rows: &'l [&'r Row],
    ops: Vec<&'r Row>,
    constraints: Vec<Constraint>,
    log: &'l ActivationLog,
    labels: Vec<Label>,
    /// The captures of each label.
    captures: [u128; LABELS],
    /// For a label of a dropped cut, what its counted drops say of it.
    given_up: [Option<GivenUp>; LABELS],
    /// For each end by expiry, the seconds that it can have read, the latest first, and
    /// behind them the end with none.
    readings: Vec<Vec<Reading>>,
    /// The entry that a fact row says was left alone, where the orders are read for it.
    spared: Option<Spared>,
    /// The reading that the orders are judged in, beside the one that every pass stands on.
    pub(super) doubt: Option<Doubt>,
    /// For each operation and each activation, the latest second that a row of that
    /// activation's tenure, of whichever key, read and answered ahead of the operation.
    read_ahead: Vec<Vec<u64>>,
    /// For each operation, the later activations that it stands behind, itself among
    /// them where it is one.
    passed: Vec<u128>,
    bounds: Vec<Bounds<'r>>,
    /// The misses that no bound reads.
    idle: u128,
}

/// What the orders of a key that stands keep: the count of members in one that breaks
/// no rule, and each claim's membership.
#[derive(Debug, Clone)]
pub(super) struct Kept {
    pub(super) members: u32,
    pub(super) claims: Vec<Member>,
    /// The members in each order, where the orders keep different ones ([`Kept::each`]).
    each: Vec<Vec<Named>>,
    /// Why the key has no pass, where it fails in a reading that its rows allow as well
    /// ([`Doubt`]).
    pub(super) doubt: Option<Inconclusive>,
    /// The publications that landed in the orders that break no rule.
    landed: u128,
    /// The losses under a publication that landed in none of those, each with it.
    lost: Vec<(u8, Failure)>,
}

impl Kept {
    /// What the `claims` keep, with no member counted and no loss.
    pub(super) const fn of(claims: Vec<Member>) -> Self {
        Self {
            members: 0,
            claims,
            each: Vec::new(),
            doubt: None,
            landed: 0,
            lost: Vec::new(),
        }
    }

    /// The first loss under a publication that landed in no order that breaks no rule. The cut
    /// can have captured the entry that it landed, and no order explains that one's loss.
    pub(super) fn loss(&self) -> Option<Failure> {
        let lost = self.lost.iter().filter(|of| self.landed & (1 << of.0) == 0);
        lost.map(|of| of.1).min_by_key(|failure| failure.0)
    }

    /// What the key keeps where it passes in `doubt`'s reading as well: what is a member
    /// there can be one.
    pub(super) fn in_doubt(mut self, other: &Self) -> Self {
        for (member, other) in self.claims.iter_mut().zip(&other.claims) {
            member.ever |= other.ever;
        }
        self
    }

    /// The members in each order, as activation and capture, without an order that keeps all
    /// that another one does.
    pub(super) fn each(&self) -> Vec<Vec<Named>> {
        if self.each.is_empty() {
            let always = self.claims.iter().filter(|of| of.always);
            return vec![always.map(|of| (of.activation, of.capture)).collect()];
        }
        self.each.clone()
    }

    /// What two readings of the key keep: a member of both is one in every order.
    pub(super) fn beside(mut self, other: Self) -> Self {
        let mut each = self.each();
        for set in other.each() {
            least(&mut each, &set, |few, all| {
                few.iter().all(|of| all.contains(of))
            });
        }
        self.each = each;
        for (member, other) in self.claims.iter_mut().zip(&other.claims) {
            member.always &= other.always;
            member.ever |= other.ever;
        }
        self.landed |= other.landed;
        self.lost.extend(other.lost);
        self
    }
}

/// `ops`, and the publications that landed in `order`.
fn landed(ops: u128, order: &Order) -> u128 {
    let landed = order.landed.iter().flatten();
    landed.fold(ops, |ops, op| ops | 1 << op)
}

/// The activation that a member belongs to, and the response of its capture row.
pub(super) type Named = (usize, Option<Ordinal>);

/// A failure with the ordinal of its row.
pub(super) type Failure = (Ordinal, Violation);

/// Whether the entry that one capture row records is a member of the retained set
/// of the activation at `activation` in every order that breaks no rule, and in
/// some. The row is named by its response: two captures can share an operation.
#[derive(Debug, Clone, Copy)]
pub(super) struct Member {
    pub(super) activation: usize,
    pub(super) capture: Option<Ordinal>,
    pub(super) always: bool,
    pub(super) ever: bool,
}

/// Where a search stands when it takes an operation: the operation, the tenure
/// that it takes effect in, and the operations taken so far.
#[derive(Clone, Copy)]
struct Step {
    i: usize,
    at: Tenure,
    done: u128,
}

impl<'r, 'l> Orders<'r, 'l> {
    /// The transition of `step`'s operation from `state`, behind the end of each
    /// tenure below it. An order that breaks a rule of a retained set ends there, or
    /// goes on where `all`. `refused` takes what the key model refuses.
    ///
    /// An end by expiry takes the least second that explains it. The order's clock stands
    /// at no less behind it, since the end read that second.
    fn step(
        &self,
        state: &Order,
        step: Step,
        all: bool,
        refused: impl FnOnce(&Order, Violation),
    ) -> Result<Transition<Order>, Option<Violation>> {
        let mut from = self.entered(state, step.at, all).ok_or(None)?;
        from.passed |= self.passed[step.i];
        if self.doubt == Some(Doubt::Late) && self.awaits(step) {
            return Err(None);
        }
        if self.tells_of_an_earlier(&from, step) {
            return Ok(Transition::Next(from));
        }
        let later = self.constraints[step.i].published_later;
        let taken = |row: &Row| {
            let second = match row.clock {
                Some(ClockSample::Seconds(second)) => second,
                _ => 0,
            };
            (second, from.key.step(row, step.at, later))
        };
        let mut dated = self.dated(step);
        let least = dated.clone().rev().map(taken).find(|of| of.1.is_ok());
        let latest = || taken(dated.next().unwrap_or(self.ops[step.i]));
        let (second, key) = least.unwrap_or_else(latest);
        let key = key.map_err(|failure| {
            refused(&from, failure);
            None
        })?;
        let key = match (key, self.again(&from, step)) {
            (Transition::Next(refused), Some(landed)) => Transition::Open { refused, landed },
            (key, _) => key,
        };
        let read = self.read_ahead[step.i][self.index(step.at)].max(second);
        let key = key.map(&from.key, |key| key.past(read));
        self.take(&from, step, key, all).ok_or(None)
    }

    /// Whether `step` takes an end ahead of an activation that it was open across.
    fn awaits(&self, step: Step) -> bool {
        let row = self.ops[step.i];
        let (from, to) = row.interval();
        let mut ops = self.ops.iter().enumerate();
        let ends = matches!(
            row.kind,
            ActionKind::Evict | ActionKind::Expire | ActionKind::VisibilityEnded
        );
        ends && ops.any(|(at, of)| {
            let answered = of.interval().1;
            let across = from < answered && answered < to;
            of.kind == ActionKind::Restart && across && step.done & (1 << at) == 0
        })
    }

    /// Whether `step` is a visibility end that finds the entry standing and tells of the removal
    /// of an earlier copy, in a reading that allows it.
    fn tells_of_an_earlier(&self, from: &Order, step: Step) -> bool {
        let row = self.ops[step.i];
        row.kind == ActionKind::VisibilityEnded
            && self.reads(row).is_some_and(|label| {
                from.removed[label] && from.key.stands(Some(self.labels[label]), step.at)
            })
    }

    /// `step`'s operation at each second that an end by expiry can have read in this order,
    /// the latest first: one whose row stands behind no operation that the order has yet to
    /// take. None for an operation of another kind.
    fn dated(&self, step: Step) -> impl DoubleEndedIterator<Item = &Row> + Clone {
        let readings = self.readings.get(step.i).into_iter().flatten();
        let read = readings.filter(move |of| of.ahead & !step.done == 0);
        read.map(|of| &of.end)
    }

    /// The key's state where `step`'s attempt lands though an entry of its label had landed,
    /// in the reading that allows it. That entry is out by then, whether a row says so or not.
    fn again(&self, from: &Order, step: Step) -> Option<KeyState> {
        let row = self.ops[step.i];
        let label = self.reads(row).filter(|_| row.pending_effect())?;
        from.landed[label]?;
        // An acknowledged publication of the label refuses every other attempt of it.
        let answered = |of: &&Row| {
            let publishes = matches!(of.kind, ActionKind::Publish | ActionKind::Replace);
            publishes && of.label == row.label && !of.pending_effect()
        };
        let asked = match self.doubt {
            Some(Doubt::Again) => true,
            _ => self.is_bound(label),
        };
        if !asked || self.ops.iter().any(answered) {
            return None;
        }
        let name = self.labels[label];
        let later = self.constraints[step.i].published_later;
        match from.key.without(name).step(row, step.at, later) {
            Ok(Transition::Open { landed, .. }) => Some(landed),
            _ => None,
        }
    }

    /// Whether the orders are read for what a binding says of the cut's entry of `label`,
    /// whichever attempt gave it ([`Doubt::Bound`]).
    fn is_bound(&self, label: usize) -> bool {
        let binds = |row: &&Row| {
            let of_label = row.label == Some(self.labels[label]) && row.key() == self.ops[0].key();
            of_label && row.is_binding()
        };
        let spared = self.spared.is_some_and(|of| of.label == label);
        self.doubt == Some(Doubt::Bound) && (spared || self.rows.iter().any(binds))
    }

    /// What `key`, the key's transition at `step`, makes of `from`.
    fn take(
        &self,
        from: &Order,
        step: Step,
        key: Transition,
        all: bool,
    ) -> Option<Transition<Order>> {
        let Step { i, at, done } = step;
        let row = self.ops[i];
        let mut next = from.clone();
        if let Some(spared) = self.spared.filter(|of| of.settled & (1 << i) != 0) {
            return Some(self.spare(from, next, i, key, spared));
        }
        if row.kind == ActionKind::Invalidate {
            return Some(self.covered(from, row, at, key));
        }
        let Some(label) = self.reads(row) else {
            return Some(key.map(&from.key, |key| next.clone().with_key(key)));
        };
        let index = self.index(at);
        let here = Some(self.labels[label]);
        let given_up = self.given_up[label];
        // A publication with the witness landed the entry below a tenure that a cut
        // started.
        let live_only = self.witnessed(from, label)
            && from.key.published_in(here) < Some(at)
            && self.log.activations()[index].cut.is_some();
        // A drop speaks of the tenures above the one that dropped the cut, and no row
        // ahead of it reads otherwise for it.
        let dropped = given_up.is_some_and(|of| at > of.tenure);
        let unheld = !from.resident[label] && dropped;
        let mut broken = None;
        match row.kind {
            ActionKind::Captured => {
                if from.landed[label].is_none() {
                    next.hollow |= 1 << i;
                }
                let holds = |captures: fn(&GivenUp) -> u128| {
                    given_up.is_some_and(|of| captures(&of) & (1 << i) != 0)
                };
                if holds(|of| of.ahead) || (from.supplied[label] && !holds(|of| of.behind)) {
                    next.carried |= 1 << i;
                }
            }
            ActionKind::Publish | ActionKind::Replace => {
                let mut landed = next.clone();
                landed.landed[label] = Some(i as u8);
                landed.late[label] = false;
                landed.latest = Some(label as u8);
                landed.supplied[label] = dropped;
                landed.resident[label] = dropped;
                let again = from.landed[label].is_some();
                let barred = !dropped && !again && self.captures[label] & done != 0;
                if again && self.doubt == Some(Doubt::Again) {
                    // No capture ahead of the second landing holds its entry. What they hold is
                    // asked where the label lands once.
                    let out = self.captures[label] & done;
                    landed.removed[label] = true;
                    let later = landed.ended.iter_mut().skip(index + 1);
                    later.for_each(|ended| *ended |= out);
                    let claims = self.bounds[index].claims.iter();
                    let unrestored = claims.filter(|of| !of.claim.restored);
                    let unrestored = unrestored.fold(0, |held, of| held | 1 << of.capture);
                    landed.members[index] &= !(out & unrestored);
                }
                let covered = self.covered_ahead(from, label, row);
                let acknowledged = self.ops.iter().enumerate().any(|(op, other)| {
                    done & (1 << op) != 0
                        && other.kind == ActionKind::Invalidate
                        && !other.pending_effect()
                        && other.covers.is_some_and(|of| of.contains(row.version))
                });
                landed.loosely[label] = !acknowledged;
                return Some(match key {
                    Transition::Next(_)
                        if row.outcome == Some(Outcome::Acknowledged) && covered =>
                    {
                        return None;
                    }
                    Transition::Next(key) if row.outcome == Some(Outcome::Acknowledged) => {
                        Transition::Next(landed.with_key(key))
                    }
                    Transition::Open { refused, .. } if barred || covered => {
                        Transition::Next(next.with_key(refused))
                    }
                    Transition::Open {
                        refused,
                        landed: key,
                    } => Transition::Open {
                        refused: next.with_key(refused),
                        landed: landed.with_key(key),
                    },
                    refused => refused.map(&from.key, |key| next.clone().with_key(key)),
                });
            }
            ActionKind::Restore => {
                let claims = self.bounds[index].claims.iter();
                let mut captures = claims.filter(|of| of.label == label).map(|of| of.capture);
                let landed_here = from.key.published_in(here) >= Some(at);
                if captures.clone().next().is_none() || landed_here {
                    broken = Some(Broken::Uncaptured);
                } else if live_only {
                    broken = Some(Broken::LiveOnly);
                }
                next.supplied[label] |= captures.any(|capture| from.carried & (1 << capture) != 0);
                next.resident[label] = dropped;
                for (_, ended) in next.ahead(index) {
                    *ended &= !self.captures[label];
                }
                next.opened = true;
            }
            ActionKind::Lookup => {
                if self.revived(from, label, step) {
                    broken = Some(Broken::Revived);
                } else if live_only {
                    broken = Some(Broken::LiveOnly);
                } else if unheld {
                    next.assumed += 1;
                }
            }
            _ if from.key.stands(here, at) => {
                if self.spared.is_some_and(|of| of.reporting == Some(i)) {
                    return None;
                }
                let bounds = &self.bounds[index];
                let opened = from.opened || bounds.opened & (done | 1 << i) != 0;
                let refusal = row.is_logical_eviction() && !opened;
                if live_only && !refusal {
                    broken = Some(Broken::LiveOnly);
                }
                next.assumed += u8::from(unheld);
                next.supplied[label] = false;
                next.resident[label] = false;
                next.removed[label] = self.doubt == Some(Doubt::Notice);
                for (_, ended) in next.ahead(index) {
                    *ended |= self.captures[label] & done;
                }
                if refusal {
                    // A row that the order takes behind this one and that ended ahead of
                    // each restore puts them all behind the eviction.
                    next.refused[label] = Some(bounds.unopened & !done != 0);
                }
            }
            // A visibility end reports a removal that an earlier row made. Behind a capture it
            // shows that a cover of unknown outcome took out what the capture holds.
            _ if from.loosely[label] && from.key.covers(self.labels[label]) => {
                for (_, ended) in next.ahead(index) {
                    *ended |= self.captures[label] & done;
                }
            }
            _ => {}
        }
        if let Some(rule) = broken {
            if !all {
                return None;
            }
            next.breaks((row.interval().1, i as u8, rule));
            next.other = true;
        }
        Some(key.map(&from.key, |key| next.clone().with_key(key)))
    }

    /// What the invalidation `row` makes of `from` with the key's transition `key`. An entry
    /// that it is the first to cover is covered by it alone, and one that it acknowledges
    /// covering is out for certain.
    fn covered(&self, from: &Order, row: &Row, at: Tenure, key: Transition) -> Transition<Order> {
        let late =
            self.doubt == Some(Doubt::Replied) && sent_behind_a_reply(self.rows, self.log, row, at);
        let refused = from.clone();
        let mut landed = from.clone();
        for (label, op) in from.landed.iter().enumerate() {
            let Some(op) = op else { continue };
            let version = self.ops[usize::from(*op)].version;
            let covers = row.covers.unwrap_or(Cover::All).contains(version);
            let known = from.key.covers(self.labels[label]);
            let attempts = self.ops.iter().filter(|row| {
                let publishes = matches!(row.kind, ActionKind::Publish | ActionKind::Replace);
                publishes && row.label == Some(self.labels[label])
            });
            landed.late[label] |= late && covers && !known && attempts.count() > 1;
            landed.loosely[label] = if !covers {
                from.loosely[label]
            } else {
                row.pending_effect() && (!known || from.loosely[label])
            };
        }
        match key {
            Transition::Unchanged => Transition::Next(refused),
            Transition::Next(key) if row.pending_effect() => {
                Transition::Next(refused.with_key(key))
            }
            Transition::Next(key) => Transition::Next(landed.with_key(key)),
            Transition::Open {
                refused: key,
                landed: covered,
            } => Transition::Open {
                refused: refused.with_key(key),
                landed: landed.with_key(covered),
            },
        }
    }

    /// What the settled invalidation `i` makes of `from`. It lands nowhere where it would
    /// cover the spared entry. Ahead of a publication of that entry which it would cover,
    /// it bars the publication ([`Orders::covered_ahead`]).
    fn spare(
        &self,
        from: &Order,
        next: Order,
        i: usize,
        key: Transition,
        spared: Spared,
    ) -> Transition<Order> {
        let label = self.labels[spared.label];
        let (refused, landed) = match key {
            Transition::Open { refused, landed } => (refused, landed),
            key => return key.map(&from.key, |key| next.clone().with_key(key)),
        };
        let refused = next.clone().with_key(refused);
        if landed.covers(label) && !from.key.covers(label) {
            return Transition::Next(refused);
        }
        let covers = |row: &Row| {
            let of = self.ops[i].covers;
            row.label == Some(label) && of.is_some_and(|of| of.contains(row.version))
        };
        let mut landed = next.with_key(landed);
        if self.ops.iter().any(|row| covers(row)) {
            landed.settled |= 1 << i;
        }
        Transition::Open { refused, landed }
    }

    /// Whether a settled invalidation that landed in the order covers the publication `row`
    /// of the spared entry.
    fn covered_ahead(&self, from: &Order, label: usize, row: &Row) -> bool {
        let of_it = self.spared.is_some_and(|of| of.label == label);
        of_it
            && self.ops.iter().enumerate().any(|(op, settled)| {
                let covers = settled.covers;
                from.settled & (1 << op) != 0 && covers.is_some_and(|of| of.contains(row.version))
            })
    }

    /// Whether `step`'s operation is a hit of a label that an earlier tenure dropped
    /// with its cut, and that no row supplied in the tenure since.
    fn revived(&self, from: &Order, label: usize, step: Step) -> bool {
        self.ops[step.i].outcome == Some(Outcome::Hit)
            && !from.supplied[label]
            && self.given_up[label].is_some_and(|of| step.at > of.tenure)
    }

    /// The place of `row`'s label where `row` changes what an order keeps beside
    /// the key's mapping, or can break a rule of a retained set.
    fn reads(&self, row: &Row) -> Option<usize> {
        let reads = match row.kind {
            ActionKind::Captured | ActionKind::Publish | ActionKind::Replace => true,
            ActionKind::Lookup => matches!(row.outcome, Some(Outcome::Hit | Outcome::Expired)),
            ActionKind::Restore
            | ActionKind::Evict
            | ActionKind::Expire
            | ActionKind::VisibilityEnded => row.records_event(),
            _ => false,
        };
        let label = row.label.filter(|_| reads)?;
        self.labels.iter().position(|&of| of == label)
    }

    fn index(&self, tenure: Tenure) -> usize {
        let activations = self.log.activations();
        let index = activations.iter().position(|of| of.tenure == tenure);
        index.unwrap_or(0)
    }

    fn witnessed(&self, state: &Order, label: usize) -> bool {
        state.landed[label].is_some_and(|op| self.ops[usize::from(op)].provider.is_some())
    }

    /// `state` in tenure `at`, behind the end of each tenure below it, or `None`
    /// where it breaks a rule on the way and not `all` orders go on.
    fn entered(&self, state: &Order, at: Tenure, all: bool) -> Option<Order> {
        let mut next = state.clone();
        let below = state.key.tenure();
        let mut current = self.index(below);
        for (index, activation) in self.log.activations().iter().enumerate() {
            if below < activation.tenure && activation.tenure <= at {
                self.leave(&mut next, current, all)?;
                self.enter(&mut next, index);
                current = index;
            }
        }
        Some(next)
    }

    fn enter(&self, state: &mut Order, index: usize) {
        state.opened = false;
        state.refused = [None; LABELS];
        state.supplied = [false; LABELS];
        state.resident = [false; LABELS];
        state.removed = [false; LABELS];
        state.late = [false; LABELS];
        let ended = std::mem::take(&mut state.ended[index]);
        state.passed = 0;
        let both = state.landed.iter().all(Option::is_some);
        let superseded = |of: &Placed<'_>| both && state.latest != Some(of.label as u8);
        let held = self.bounds[index].claims.iter().filter(|of| {
            let gone =
                self.witnessed(state, of.label) || superseded(of) || ended & (1 << of.capture) != 0;
            self.hollow(state, of) || !gone
        });
        let held = held.fold(0, |held, of| held | 1 << of.capture);
        // Out by another label's attempt alone.
        let latest = state
            .latest
            .and_then(|label| state.landed[usize::from(label)]);
        let attempt = latest.is_some_and(|op| self.ops[usize::from(op)].pending_effect());
        let unsure = self.bounds[index].claims.iter().filter(|of| {
            let capture = 1 << of.capture;
            attempt && superseded(of) && ended & capture == 0 && !self.witnessed(state, of.label)
        });
        let unsure = unsure.fold(0, |unsure, of| unsure | 1 << of.capture);
        for (sets, set) in [(&mut state.members, held), (&mut state.unsure, unsure)] {
            sets.resize(index, 0);
            sets.push(set);
        }
    }

    /// Whether the capture of a claim stands ahead of every landing of its label. The
    /// cut holds the entry all the same, so no effect takes it out.
    fn hollow(&self, state: &Order, of: &Placed<'_>) -> bool {
        state.hollow & (1 << of.capture) != 0
    }

    /// The losses of the tenure at `index`: each member that it neither restored nor
    /// lost to damage nor covers. A capture that a cover took out is owed no longer, so the
    /// activation is not held to it where damage is asked.
    fn losses(&self, state: &Order, index: usize) -> impl Iterator<Item = (&Placed<'r>, Fault)> {
        let claims = self.bounds[index].claims.iter();
        let taken = claims.clone().filter(|of| self.taken(state, of));
        let taken = taken.fold(0, |taken, of| taken | 1 << of.capture);
        let owed = state.members.get(index).copied().unwrap_or(0) & !taken;
        // Where a restore is taken to have read the damaged unit, each capture that no cover
        // took out answers for it, one that an end took out among them.
        let held = match self.doubt {
            Some(Doubt::Read) => !taken,
            _ => owed,
        };
        let at = self.log.activations()[index].at.0;
        let claims = claims.filter(move |of| {
            owed & (1 << of.capture) != 0 && !of.claim.restored && !self.excused(index, of, held)
        });
        claims.map(move |of| {
            let rule = if state.refused[of.label] == Some(true) {
                Broken::Stale
            } else {
                Broken::Lost
            };
            (of, (at, of.capture as u8, rule))
        })
    }

    /// Whether damage accounts for the loss of a claim in an order that holds its
    /// activation to the captures `held`.
    fn excused(&self, index: usize, of: &Placed<'_>, held: u128) -> bool {
        let claims = self.bounds[index].claims.iter();
        let (held, out): (Vec<&Placed<'_>>, Vec<_>) = (claims
            .filter(|other| other.label == of.label))
        .partition(|other| held & (1 << other.capture) != 0);
        let held: Vec<&Row> = held.iter().map(|of| of.claim.entry).collect();
        let activation = &self.log.activations()[index];
        let surely = self.doubt == Some(Doubt::Read);
        let excused = |held| excused(self.rows, self.log, activation, of.claim.entry, held);
        self.accounted(of) || (!out.is_empty() && excused((&held, surely)))
    }

    /// Whether damage accounts for the loss of a claim beside every capture of its cut.
    fn accounted(&self, of: &Placed<'_>) -> bool {
        match self.doubt {
            Some(Doubt::Read) => of.claim.surely,
            _ => of.claim.excused,
        }
    }

    /// Whether an invalidation covers the entry of a claim whose tenure restored it
    /// nowhere.
    fn taken(&self, state: &Order, of: &Placed<'_>) -> bool {
        let covered = state.key.covers(self.labels[of.label]) && !state.late[of.label];
        !self.hollow(state, of) && covered
    }

    fn leave(&self, state: &mut Order, index: usize, all: bool) -> Option<()> {
        let losses: Vec<(&Placed<'_>, Fault)> = self.losses(state, index).collect();
        if !all && !losses.is_empty() {
            return None;
        }
        for (of, fault) in losses {
            state.breaks(fault);
            if self.hollow(state, of) {
                continue;
            }
            let refused = state.refused[of.label].map(|_| Broken::Stale);
            let lost = (fault.0, fault.1, refused.unwrap_or(fault.2));
            state.lost[of.label] = state.lost[of.label].or(Some(lost));
        }
        for of in &self.bounds[index].claims {
            // No effect excuses the loss of a capture ahead of every landing. Whether one of
            // unknown outcome took the entry out is open for the account all the same.
            let covered = state.loosely[of.label] && state.key.covers(self.labels[of.label]);
            let superseded = self.hollow(state, of) && state.unsure[index] & (1 << of.capture) != 0;
            let open = covered || superseded;
            if !of.claim.restored && (open || self.taken(state, of)) {
                let held = state.members[index] & (1 << of.capture);
                state.members[index] &= !held;
                if open {
                    state.unsure[index] |= held;
                } else {
                    state.unsure[index] &= !(1 << of.capture);
                }
            }
        }
        Some(())
    }

    /// `state` at the end of the history.
    fn finished(&self, state: &Order, all: bool) -> Option<Order> {
        let last = self.log.activations().len() - 1;
        let mut next = self.entered(state, self.log.activations()[last].tenure, all)?;
        self.leave(&mut next, last, all)?;
        Some(next)
    }

    fn explore(
        &self,
        budget: &mut SearchBudget,
        step: impl Fn(&Order, Step) -> Result<Transition<Order>, Option<Violation>>,
        complete: impl FnMut(usize, &Order) -> Result<ControlFlow<()>, Inconclusive>,
    ) -> Result<(), Inconclusive> {
        budget.start_key();
        let (ops, constraints) = (&self.ops, &self.constraints);
        let step = |state: &Order, i, at, done| step(state, Step { i, at, done });
        let start = [Order {
            members: vec![0],
            unsure: vec![0],
            ended: vec![0; self.bounds.len()],
            ..Order::default()
        }];
        explore(ops, constraints, &start, self.idle, budget, step, complete)?;
        Ok(())
    }

    /// The first order that breaks no rule and assumes the fewest holds.
    fn first(&self, budget: &mut SearchBudget) -> Result<Option<Order>, Inconclusive> {
        let mut found: Option<Order> = None;
        self.explore(
            budget,
            |state, step| self.step(state, step, false, |_, _| {}),
            |_, state| {
                let order = self.finished(state, false);
                let fewer = |of: &Order| {
                    found
                        .as_ref()
                        .is_none_or(|known| of.assumed < known.assumed)
                };
                if let Some(order) = order.filter(fewer) {
                    found = Some(order);
                }
                Ok(match &found {
                    Some(Order { assumed: 0, .. }) => ControlFlow::Break(()),
                    _ => ControlFlow::Continue(()),
                })
            },
        )?;
        Ok(found)
    }

    /// Where `fault` stands against another: by its row, then by its rule, then by
    /// the row that it names.
    fn place(&self, (at, op, rule): Fault) -> (u32, Broken, u32) {
        (at, rule, self.ops[usize::from(op)].interval().1)
    }

    /// The first failure of an order that the key model refuses with `failure`
    /// behind `from`. A loss counts where no invalidation is left that could cover
    /// its entry.
    fn refusal(&self, from: &Order, step: Step, failure: Violation) -> Refusal {
        let owed = |state: &Order, index: usize| {
            let tenure = self.log.activations()[index].tenure;
            let covers = |of: &Placed<'_>| {
                let landed = state.landed[of.label].filter(|_| !self.hollow(state, of));
                let landed = landed.map(|op| self.ops[usize::from(op)].version);
                self.ops.iter().enumerate().any(|(op, row)| {
                    row.kind == ActionKind::Invalidate
                        && step.done & (1 << op) == 0
                        && self.log.tag(row) == tenure
                        && landed.is_some_and(|of| row.covers.unwrap_or(Cover::All).contains(of))
                })
            };
            let mut losses = self.losses(state, index).filter(|(of, _)| !covers(of));
            losses.next().map(|of| of.1)
        };
        let index = self.index(step.at);
        // The last activation of a full mask has none behind it.
        let behind = index + 1 < self.bounds.len() && from.passed & (1 << (index + 1)) != 0;
        let passed = behind.then(|| {
            let mut next = from.clone();
            self.enter(&mut next, index + 1);
            owed(&next, index + 1)
        });
        let passed = passed.flatten();
        let first = from.first.into_iter().chain(owed(from, index));
        let first = first.chain(passed).min_by_key(|&fault| (fault.0, fault.2));
        let row = self.ops[step.i];
        let hit = self.reads(row).filter(|_| row.kind == ActionKind::Lookup);
        let rule = if hit.is_some_and(|label| self.revived(from, label, step)) {
            Broken::Revived.rule()
        } else {
            failure.rule
        };
        // A row that is open across an activation stands on the side where it was taken.
        let (began, ended) = row.interval();
        let at = if behind { ended } else { began };
        let refused = (at, step.i as u8, rule);
        first.map_or(refused, |(at, op, rule)| (at, op, rule.rule()))
    }

    /// What every order says. A search that stops ahead of the last one names nothing:
    /// what it read is a part.
    fn word(&self, budget: &mut SearchBudget) -> Result<Word, Inconclusive> {
        let word = RefCell::new(Word::default());
        let asked = (self.spared).map_or(u128::MAX, |of| self.captures[of.label]);
        let step = |state: &Order, step: Step| {
            self.step(state, step, true, |from, failure| {
                if failure.rule == REGRESSED {
                    return;
                }
                let row = self.reads(self.ops[step.i]);
                let landed = row.map(|label| from.landed[label].is_some());
                let refused = (self.refusal(from, step, failure), landed);
                let place = |of: &(Refusal, Option<bool>)| {
                    let (at, op, _) = of.0;
                    (at, self.ops[usize::from(op)].interval().1, of.1)
                };
                let known = &mut word.borrow_mut().refused;
                if known.as_ref().is_none_or(|of| place(of) < place(&refused)) {
                    *known = Some(refused);
                }
            })
        };
        let complete = |_: usize, state: &Order| {
            let mut word = word.borrow_mut();
            let order = self.finished(state, true).unwrap_or_default();
            if word.assumed.is_some_and(|of| of < order.assumed) {
                return Ok(ControlFlow::Continue(()));
            }
            if word.assumed != Some(order.assumed) {
                *word = Word {
                    assumed: Some(order.assumed),
                    refused: word.refused,
                    ..Word::default()
                };
            }
            if !order.other {
                let spared = self.spared.and_then(|of| {
                    order.landed[of.label].filter(|_| !self.witnessed(&order, of.label))
                });
                word.keep(&order, asked, spared);
            }
            let Some(first) = order.first else {
                let (clean, members) = word.clean.unwrap_or((0, order.count()));
                word.clean = Some((landed(clean, &order), members));
                return Ok(ControlFlow::Continue(()));
            };
            if word
                .broken
                .is_none_or(|of| self.place(of) < self.place(first))
            {
                word.broken = Some(first);
            }
            for label in 0..self.labels.len() {
                let landed = order.landed[label];
                let landed =
                    landed.filter(|_| self.is_bound(label) || !self.witnessed(&order, label));
                if let (Some(op), Some(fault), false) = (landed, order.lost[label], order.other) {
                    word.lost.push((op, fault));
                }
            }
            Ok(ControlFlow::Continue(()))
        };
        self.explore(budget, step, complete)?;
        Ok(word.into_inner())
    }

    /// What the orders of the key keep, with each claim's membership where `account`.
    ///
    /// # Errors
    ///
    /// A failure with the ordinal of its row, of the order that gets furthest where each one
    /// breaks a rule. A key that has an order keeps its losses for [`Kept::loss`].
    pub(super) fn judge(
        &self,
        budget: &mut SearchBudget,
        account: bool,
    ) -> Result<Result<Kept, Failure>, Inconclusive> {
        self.bounded(budget.limit())?;
        // One order gives every claim's membership where each order gives the same.
        let early = !account || self.settled();
        let found = if early { self.first(budget)? } else { None };
        if let Some(found) = &found
            && found.assumed == 0
            && !self.leaves_a_landing(found)
        {
            return Ok(Ok(Kept {
                members: found.count(),
                claims: self.members(&found.members, &found.members),
                each: Vec::new(),
                doubt: None,
                landed: landed(0, found),
                lost: Vec::new(),
            }));
        }
        let mut word = self.word(budget)?;
        let failure = |(at, op, rule): Refusal| {
            let violation = Violation {
                obligation: Obligation::Restart,
                op: self.ops[usize::from(op)].op,
                rule,
            };
            (Ordinal(at), violation)
        };
        let named = |(at, op, rule): Fault| failure((at, op, rule.rule()));
        let Some((landed, members)) = word.clean else {
            // An end that took hold late lost nothing in an order that does not go to its end.
            let refused = word.refused.filter(|_| self.doubt != Some(Doubt::Late));
            let refused = refused.map(|of| failure(of.0));
            let broken = word.broken.map(named).or(refused);
            return Ok(Err(broken.unwrap_or_else(|| self.no_order())));
        };
        word.lost.retain(|of| landed & (1 << of.0) == 0);
        word.lost.sort_by_key(|of| self.place(of.1));
        word.lost.dedup();
        let kept = word.members.unwrap_or_default();
        let set = |set: &Vec<u128>| {
            let held = self.members(set, set).into_iter().filter(|of| of.always);
            held.map(|of| (of.activation, of.capture)).collect()
        };
        let each = kept.each.iter().map(set).collect();
        Ok(Ok(Kept {
            members,
            claims: self.members(&kept.always, &kept.ever),
            each,
            doubt: None,
            landed,
            lost: word
                .lost
                .into_iter()
                .map(|(op, fault)| (op, named(fault)))
                .collect(),
        }))
    }

    fn no_order(&self) -> Failure {
        let violation = Violation {
            obligation: Obligation::Restart,
            op: self.ops.first().map_or(OpId(0), |row| row.op),
            rule: rule!("no legal order of the key's operations"),
        };
        (Ordinal(u32::MAX), violation)
    }

    /// Whether the rows alone order everything that decides a membership, so each
    /// order gives the same members: no effect of the key is of unknown outcome, and
    /// no two rows that move an entry overlap.
    fn settled(&self) -> bool {
        let moves = |row: &&&Row| !matches!(row.kind, ActionKind::Lookup | ActionKind::Fill);
        let mut moving: Vec<&&Row> = self.ops.iter().filter(moves).collect();
        moving.sort_by_key(|row| (self.log.tag(row), row.interval()));
        // An activation stands among the operations only where a row is open across it.
        let open = moving.iter().any(|row| row.kind == ActionKind::Restart);
        let apart = moving.windows(2).all(|pair| {
            self.log.tag(pair[0]) < self.log.tag(pair[1])
                || pair[0].interval().1 < pair[1].interval().0
        });
        apart && !open && !self.ops.iter().any(|row| row.pending_effect())
    }

    /// Whether a publication that `found` refuses may have landed without the
    /// witness, or with a binding, an entry that a tenure can lose.
    fn leaves_a_landing(&self, found: &Order) -> bool {
        let publications = self.ops.iter().zip(&self.constraints).enumerate();
        let mut refused = publications.filter(|(op, (row, constraint))| {
            matches!(row.kind, ActionKind::Publish | ActionKind::Replace)
                && (row.provider.is_none() || self.reads(row).is_some_and(|of| self.is_bound(of)))
                && !constraint.landings.is_empty()
                && !found.landed.contains(&Some(*op as u8))
        });
        refused.any(|(_, (row, _))| {
            let claims = self.bounds.iter().flat_map(|bounds| &bounds.claims);
            claims.clone().any(|of| {
                of.claim.entry.label == row.label && !of.claim.restored && !self.accounted(of)
            })
        })
    }

    /// Refuses a key with more operations or more activations than a search has places for.
    fn bounded(&self, limit: u32) -> Result<(), Inconclusive> {
        if self.ops.len().max(self.bounds.len()) > WIDTH {
            return Err(Inconclusive::SearchBound { limit });
        }
        Ok(())
    }

    /// The claims of the key over the orders in which no effect of unknown outcome that
    /// `settled` picks newly covers the entry of `label` or lands ahead of it over its
    /// version. An entry that each order keeps in which one publication without the witness
    /// landed it counts as one that each order keeps, since the cut can have captured that
    /// one. It is a failure where the rows admit no such order with a landing ahead of each
    /// capture of that label.
    pub(super) fn sparing(
        &mut self,
        label: Option<Label>,
        settled: &dyn Fn(&Row) -> bool,
    ) -> Result<Result<Kept, Failure>, Inconclusive> {
        self.spare_entry(label, settled, None)?;
        let word = self.word(&mut SearchBudget::per_key())?;
        let members = word.members.filter(|of| of.hollow < 2);
        Ok(members.map_or_else(
            || Err(self.no_order()),
            |mut kept| {
                for (_, under) in &kept.under {
                    let all = kept.always.iter_mut().zip(under);
                    all.for_each(|(all, under)| *all |= under);
                }
                Ok(Kept::of(self.members(&kept.always, &kept.ever)))
            },
        ))
    }

    /// Reads the orders for the entry of `label` ([`Spared`]).
    fn spare_entry(
        &mut self,
        label: Option<Label>,
        settled: &dyn Fn(&Row) -> bool,
        reporting: Option<&Row>,
    ) -> Result<(), Inconclusive> {
        self.bounded(SEARCH_BOUND)?;
        let label = self.labels.iter().position(|&of| Some(of) == label);
        let picked = self.ops.iter().enumerate().filter(|(_, row)| settled(row));
        let settled = picked.fold(0_u128, |picked, (op, _)| picked | 1 << op);
        let named = |of: &Row, row: &Row| (of.op, of.kind) == (row.op, row.kind);
        let reporting = reporting.and_then(|row| self.ops.iter().position(|of| named(of, row)));
        self.spared = label.map(|label| Spared {
            label,
            settled,
            reporting,
        });
        Ok(())
    }

    /// Whether some order of the key has `end` behind a row that had taken out the entry of
    /// `label`, and each capture of it behind a landing, where no effect of unknown outcome
    /// that `settled` picks did. What the order breaks of a retained set is not asked.
    pub(super) fn reports(
        &mut self,
        label: Option<Label>,
        settled: &dyn Fn(&Row) -> bool,
        end: &Row,
    ) -> Result<bool, Inconclusive> {
        self.spare_entry(label, settled, Some(end))?;
        let captures = self.spared.map_or(0, |of| self.captures[of.label]);
        let mut told = false;
        let step = |state: &Order, step: Step| self.step(state, step, true, |_, _| {});
        let complete = |_: usize, state: &Order| {
            told |= state.hollow & captures == 0;
            Ok(if told {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            })
        };
        self.explore(&mut SearchBudget::per_key(), step, complete)?;
        Ok(told)
    }

    /// Gives each end by expiry the seconds of the rows of `live` that it `reads`, each with
    /// the operations that come ahead of that row in the end's tenure. An end that stands
    /// ahead of one of them stands ahead of the row, and has not read it. Nor has one that
    /// comes ahead of the row itself.
    pub(super) fn date(&mut self, live: &[&Row], reads: &dyn Fn(&Row, &Row) -> bool) {
        let ends = self.ops.iter().enumerate().map(|(at, end)| {
            if !end.ends_by_expiry() {
                return Vec::new();
            }
            let tenure = self.log.tag(end);
            let ahead = |read: &Row| {
                let ops = self
                    .ops
                    .iter()
                    .zip(&self.constraints)
                    .enumerate()
                    .take(WIDTH);
                let ahead = ops.filter(|&(op, (row, constraint))| {
                    op != at
                        && constraint.place == Place::In(tenure)
                        && row.interval().1 > end.interval().0
                        && ((row.op, row.kind) == (read.op, read.kind)
                            || precedes(live, row, read, tenure, self.log))
                });
                ahead.fold(0_u128, |ahead, (op, _)| ahead | 1 << op)
            };
            let ahead_of = |row: &Row| precedes(live, end, row, tenure, self.log);
            let read = live.iter().filter(|row| reads(row, end) && !ahead_of(row));
            let mut read: Vec<(u64, &Row)> =
                read.filter_map(|row| Some((row.sample()?, *row))).collect();
            read.sort_by_key(|of| std::cmp::Reverse(of.0));
            let mut readings = Vec::<Reading>::new();
            let latest = read
                .into_iter()
                .map(|(second, row)| (Some(second), ahead(row)));
            for (second, ahead) in latest.chain([(None, 0)]) {
                let mut end = (*end).clone();
                end.clock = second.map(ClockSample::Seconds);
                readings.push(Reading { ahead, end });
            }
            readings
        });
        self.readings = ends.collect();
    }

    /// Refuses each effect of unknown outcome that `refuses` picks.
    pub(super) fn refuse(&mut self, refuses: &dyn Fn(&Row) -> bool) {
        for (row, constraint) in self.ops.iter().zip(&mut self.constraints) {
            if refuses(row) {
                constraint.landings.clear();
            }
        }
    }

    fn members(&self, always: &[u128], ever: &[u128]) -> Vec<Member> {
        let claims = self.bounds.iter().enumerate().flat_map(|(index, bounds)| {
            let holds = move |sets: &[u128], of: &Placed<'_>| {
                sets.get(index)
                    .is_some_and(|set| set & (1 << of.capture) != 0)
            };
            bounds.claims.iter().map(move |of| Member {
                activation: index,
                capture: of.claim.entry.responded,
                always: holds(always, of),
                ever: holds(ever, of),
            })
        });
        claims.collect()
    }
}

/// Whether `row` was sent in the tenure `at` behind a live lookup that the tenure answered on the
/// same key, by its answer or by its place.
pub(super) fn sent_behind_a_reply(
    rows: &[&Row],
    log: &ActivationLog,
    row: &Row,
    at: Tenure,
) -> bool {
    let of_key = |look: &Row| look.key() == row.key() || look.acquired_key() == row.key();
    rows.iter().any(|look| {
        look.kind == ActionKind::Lookup
            && of_key(look)
            && !look.evidence.is_recovery()
            && look.outcome.is_some_and(Outcome::is_answer)
            && log.tag(look) == at
            && precedes(rows, look, row, at, log)
    })
}

/// The orders of the operations `searched` of `key` and of its captures. `rows` are the
/// history's, `live` its live ones and `restarts` its activations at their answers,
/// beside the `claims` of every key and the `drops`.
pub(super) fn orders<'r, 'l>(
    (live, rows, restarts): (&[&'r Row], &'l [&'r Row], &'r [Row]),
    log: &'l ActivationLog,
    key: KeyId,
    searched: &[&'r Row],
    claims: &[Claim<'r>],
    drops: &[Dropped],
) -> Orders<'r, 'l> {
    let mut ops = searched.to_vec();
    let captured = rows.iter().copied().filter(|row| {
        row.kind == ActionKind::Captured
            && row.records_event()
            && row.key() == Some(key)
            && row.label.is_some()
    });
    ops.extend(captured);
    ops.sort_by_key(|row| (row.responded, row.invoked));
    let mut labels: Vec<Label> = ops.iter().filter_map(|row| row.label).collect();
    labels.sort_unstable_by_key(|label| label.0);
    labels.dedup();
    let mut constraints = constraints(live, &ops, log);
    let activations = log.activations();
    let passes = |row: &Row| {
        let later = activations
            .iter()
            .enumerate()
            .take(WIDTH)
            .filter(|(_, of)| of.tenure > log.tag(row) && row.interval().0 > of.at.0);
        later.fold(0_u128, |later, (index, _)| later | 1 << index)
    };
    let mut passed: Vec<u128> = ops.iter().map(|row| passes(row)).collect();
    // A use, an end or a restore that is open across a later activation stands on
    // either side of it, so that activation is an operation of its tenure too.
    let pairs = activations
        .iter()
        .enumerate()
        .take(WIDTH)
        .flat_map(|(index, activation)| {
            activations[..index]
                .iter()
                .map(move |below| (index, activation, below))
        });
    for (index, activation, below) in pairs {
        let open = ops.iter().any(|row| {
            let (from, to) = row.interval();
            let moves = matches!(
                row.kind,
                ActionKind::Lookup
                    | ActionKind::Restore
                    | ActionKind::Evict
                    | ActionKind::Expire
                    | ActionKind::VisibilityEnded
            );
            moves && log.tag(row) == below.tenure && from < activation.at.0 && activation.at.0 < to
        });
        let restart = restarts
            .iter()
            .find(|row| row.responded == Some(activation.at));
        let (true, Some(restart)) = (open, restart) else {
            continue;
        };
        passed.push(1 << index);
        ops.push(restart);
        constraints.push(Constraint {
            ceiling: None,
            domain: None,
            place: Place::In(below.tenure),
            timeline: log.timeline(restart),
            latest: below.tenure,
            published_later: false,
            landings: Vec::new(),
            placements: Vec::new(),
        });
    }
    let read_ahead = ops.iter().map(|row| {
        let ahead = live
            .iter()
            .filter(|read| read.interval().1 < row.interval().0);
        let of = |tenure| {
            let read = ahead
                .clone()
                .filter(|read| log.clock_domain(read) == Some(tenure));
            read.filter_map(|read| read.sample()).max().unwrap_or(0)
        };
        activations
            .iter()
            .map(|activation| of(activation.tenure))
            .collect()
    });
    let read_ahead = read_ahead.collect();
    let mask = |picked: &dyn Fn(&Row) -> bool| {
        let ops = ops.iter().enumerate().take(WIDTH);
        let picked = ops.filter(|(_, row)| picked(row));
        picked.fold(0_u128, |ops, (at, _)| ops | 1 << at)
    };
    let mut captures = [0_u128; LABELS];
    let mut given_up = [None; LABELS];
    for (at, &label) in labels.iter().enumerate().take(LABELS) {
        let of_label = |row: &Row| row.kind == ActionKind::Captured && row.label == Some(label);
        captures[at] = mask(&of_label);
        let mut of_it = drops.iter().filter(|of| {
            mask(&|row| of_label(row) && row.responded < Some(of.at) && row.cut == Some(of.cut))
                != 0
        });
        let behind = of_it.clone().fold(0, |behind, of| {
            let below = |row: &Row| row.responded > Some(of.at) && log.tag(row) <= of.tenure;
            behind | mask(&|row| of_label(row) && below(row))
        });
        given_up[at] = of_it.next().map(|of| GivenUp {
            tenure: of.tenure,
            ahead: mask(&|row| of_label(row) && row.responded < Some(of.at)),
            behind,
        });
    }
    let mut idle = mask(&|row| {
        row.kind == ActionKind::Lookup
            && !matches!(row.outcome, Some(Outcome::Hit | Outcome::Expired))
    });
    let bounds = activations.iter().enumerate().map(|(index, activation)| {
        let here = |row: &Row| log.tag(row) == activation.tenure;
        let others: Vec<(u32, u32)> = rows
            .iter()
            .filter(|row| {
                row.kind == ActionKind::Restore
                    && row.records_event()
                    && row.key() != Some(key)
                    && row.cut == activation.cut
                    && here(row)
            })
            .map(|row| row.interval())
            .collect();
        let claims = claims
            .iter()
            .filter(|claim| claim.activation == index && claim.entry.key() == Some(key));
        let claims = claims.filter_map(|&claim| {
            Some(Placed {
                claim,
                label: labels
                    .iter()
                    .position(|&of| Some(of) == claim.entry.label)?,
                capture: ops.iter().position(|row| std::ptr::eq(*row, claim.entry))?,
            })
        });
        let opened = mask(&|row| here(row) && others.iter().any(|of| of.1 < row.interval().0));
        let unopened = mask(&|row| here(row) && others.iter().all(|of| row.interval().1 < of.0));
        if !others.is_empty() {
            idle &= !(opened | unopened);
        }
        Bounds {
            claims: claims.collect(),
            opened,
            unopened,
        }
    });
    let bounds = bounds.collect();
    Orders {
        rows,
        ops,
        constraints,
        log,
        labels,
        captures,
        given_up,
        readings: Vec::new(),
        spared: None,
        doubt: None,
        read_ahead,
        passed,
        bounds,
        idle,
    }
}
