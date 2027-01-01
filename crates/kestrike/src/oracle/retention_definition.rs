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
//!   invalidation that nobody answered, or by one that the tenure acknowledged and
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
//!   lookup that got a reply, whatever the reply says: the row ends ahead of that reply. A
//!   lookup that timed out, was
//!   cancelled or was dropped got none. The row was recorded under
//!   the hypothesis, or under the profile and the identity of the device, of the
//!   activation's row. Damage of a unit begins ahead of the
//!   activation too, which is recorded behind the end of the load.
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
//! Outside this judge: a drop of a cut, a refused load, a cold start, an
//! activation of a cut that no row recorded, a delivery, a fact row, a close, a
//! slot's release and rows of several clients.

use super::action::ActionKind;
use super::coverage::Cover;
use super::evidence::Scope;
use super::ids::{ClockSample, CutId, KeyId, Label, OpId, Tenure};
use super::outcome::{NoInformation, Outcome, VisibilityCause};
use super::row::Row;
use super::tenure::Place;

pub(super) const LOST: &str = "a retained entry outside every damage set was lost on host loss";
pub(super) const STALE: &str = "a recovery-time stale refusal stood in for a recorded eviction";
pub(super) const LIVE_ONLY: &str = "a recovery restored a live-only entry";
pub(super) const UNCAPTURED: &str = "a recovery restored an entry its cut never captured";
const UNNAMED: &str = "a recorded restore from a checkpoint the store did not name";
const UNPUBLISHED_RESTORE: &str = "a recorded restore of a version never published";
pub(super) const COVERED_RESTORE: &str = "a recorded restore of a covered version";
const UNPUBLISHED_HIT: &str = "a hit of a version no linearized fill published";
const LATER_HIT: &str = "a tenure served a version only a later tenure published";
pub(super) const COVERED_HIT: &str = "a hit of a version an acknowledged invalidation covered";
const REMOVED_HIT: &str = "a hit after a recorded removal of its label in the same tenure";
const LATE_HIT: &str = "a hit at or past the deadline";
const NOT_LAPSED: &str = "Expired without a published label past its deadline";
const UNPUBLISHED_END: &str = "a removal of a label the key never held";
pub(super) const COVERED_END: &str = "a removal selected a label an invalidation covered";
const SECOND_END: &str = "a removal selected a label already removed";
const FILL_CURRENT: &str = "an eviction while a fill is current";
const EARLY_EXPIRY: &str = "expiry removed a label before its deadline";
const EARLY_END: &str = "a visibility end by expiry before the deadline";
pub(super) const UNSAMPLED: &str = "a publication acknowledged without a clock sample";
pub(super) const REVOKED: &str = "a fill revoked by an invalidation or a tenure change published";
const UNFILLED: &str = "a publication without an acknowledged fill";
const TWICE: &str = "a publication label was published twice";
const LATE_PUBLICATION: &str = "a publication at or past its deadline";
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
    scope: Option<Scope>,
    op: OpId,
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
    /// The labels that this tenure may leave out: those that stood covered at its start,
    /// and those that an invalidation covered since which it acknowledged to a request of
    /// before its activation, or which nobody answered.
    spared: Vec<Label>,
    /// What this tenure has to restore: a held capture and its landing.
    owed: Vec<(usize, Option<usize>)>,
    faults: Vec<Fault>,
}

impl State {
    fn landing(&self, label: Label) -> Option<&Landing> {
        self.landings.iter().find(|landing| landing.label == label)
    }

    fn is_covered(&self, landing: &Landing) -> bool {
        self.covered.contains(&landing.label)
            || (self.covers.iter()).any(|&cover| names(cover, landing.version))
    }

    /// Breaks the rule `broken`, where there is one, at `unit`.
    fn fail_by(&mut self, broken: Broken, unit: &Unit<'_>) {
        self.faults.extend(broken.map(|(text, check)| Fault {
            text,
            op: unit.row.op,
            kind: unit.row.kind,
            own: ![LIVE_ONLY, UNCAPTURED].contains(&text),
            at: (unit.row.responded.map_or(0, |at| at.0), check, 0),
            lost: None,
        }));
    }
}

/// Whether `cover` names `version`. A publication of no version is named by no
/// interval, and one of version 0 by each.
fn names(cover: Cover, version: Option<u64>) -> bool {
    match (cover, version) {
        (Cover::All, _) | (Cover::Range { .. }, Some(0)) => true,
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
    started: Vec<Started>,
    units: Vec<Unit<'r>>,
    held: Vec<Held>,
}

impl<'r> Judge<'r> {
    fn of(rows: &'r [Row], key: KeyId) -> Self {
        let mut started = vec![Started {
            at: 0,
            tenure: Tenure::INITIAL,
            cut: None,
            scope: None,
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
            let last = started.last().map_or(0, |last| last.tenure.g);
            let next = Tenure { g: last + 1, a: 0 };
            started.push(Started {
                at: instant(row),
                tenure: row.tenure.unwrap_or(next),
                cut: row.cut,
                scope: row.evidence.scope(),
                op: row.op,
            });
        }
        let captures = recorded(ActionKind::Captured);
        let mut held = Vec::<Held>::new();
        for (by, start) in started.iter().enumerate().skip(1) {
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
        let mut judge = Self {
            rows,
            started,
            units: Vec::new(),
            held,
        };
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
    /// held to the captures of `owed`: a damage row behind it on the activation's device, at
    /// or below the activated tenure and ahead of that tenure's first answered lookup, on the
    /// whole volume, or on a unit that the capture names and begun ahead of the activation.
    ///
    /// A restore reads behind a damage row where it began behind the row's end and its tenure's
    /// activation stands on the activation's device.
    ///
    /// A restore of another entry of the cut reads a row unit as well, where each capture
    /// of that entry ahead of the restoring tenure's activation names it: a damage row that it
    /// reads behind excuses nothing on that unit, where the row began ahead of that
    /// activation, at which the load's reads had ended.
    ///
    /// The row units that a restore can have read are those of every capture of the
    /// entry in its cut ahead of the restoring tenure's activation. For each of them,
    /// were it the one read, some capture on it that the activation is held to has to
    /// be left with nothing that excuses it: no damage of its row unit behind the
    /// capture that the restore does not read behind, and no damage of its payload unit
    /// behind the capture. Only then does the restore retire the damage that it reads behind on
    /// those row units. One unit whose captures all stay excused leaves a doubt, and a
    /// doubt retires nothing. No restore retires damage of a payload unit, unless the
    /// entry's row stands on it too.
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
        let answered = |row: &&Row| {
            row.kind == ActionKind::Lookup
                && self.tag(row) == by
                && (row.outcome).is_some_and(Outcome::is_answer)
        };
        let first = rows.iter().filter(answered).map(instant).min();
        let started = &self.started[by];
        let damage: Vec<&Row> = (rows.iter())
            .filter(|row| {
                row.kind == ActionKind::Damaged
                    && row.records_event()
                    && self.tag(row) <= by
                    && row.evidence.scope() == started.scope
                    && first.is_none_or(|first| instant(row) < first)
                    && (row.damaged_unit.is_none() || row.interval().0 < started.at)
            })
            .collect();
        let counts = |row: &&Row| {
            (self.tag(row) == by || instant(row) < started.at)
                && self.started[self.tag(row)].scope == started.scope
        };
        let behind = |restore: &Row, row: &Row| instant(row) < restore.interval().0;
        // Each row unit that a restore read, where the cut captured the restore's entry on that unit alone, with the
        // restore.
        let beside: Vec<(u32, &Row)> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Restore && row.records_event() && row.cut == cut)
            .filter(counts)
            .filter_map(|restore| {
                let activated = self.started[self.tag(restore)].at;
                let mut read = rows.iter().filter(|row| {
                    row.kind == ActionKind::Captured
                        && row.records_event()
                        && (row.key(), row.label, row.cut) == (restore.key(), restore.label, cut)
                        && instant(row) < activated
                });
                let (unit, _) = read.next()?.captured_units?;
                let alone = read.all(|row| row.captured_units.is_some_and(|of| of.0 == unit));
                alone.then_some((unit, restore))
            })
            .collect();
        let whole = |unit: u32, row: &Row| {
            (beside.iter()).any(|&(read, restore)| {
                let activated = self.started[self.tag(restore)].at;
                read == unit && behind(restore, row) && row.interval().0 < activated
            })
        };
        let struck = |unit: u32, captured: u32, restore: &Row, row_unit: bool| {
            (damage.iter()).any(|row| {
                captured < instant(row)
                    && row.damaged_unit.is_none_or(|damaged| {
                        damaged == unit && !(row_unit && (behind(restore, row) || whole(unit, row)))
                    })
            })
        };
        let retires = |restore: &Row, unit: u32, damage: &Row| {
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
                                && !struck(row_unit, other.at, restore, true)
                                && !struck(
                                    payload_unit,
                                    other.at,
                                    restore,
                                    payload_unit == row_unit,
                                )
                        })
                })
            };
            behind(restore, damage) && read.contains(&unit) && read.iter().all(leaves_one)
        };
        let retired = |unit: u32, damage: &Row| {
            let of_entry = |row: &&Row| {
                row.kind == ActionKind::Restore
                    && row.records_event()
                    && (row.label, row.cut) == (Some(label), cut)
            };
            (rows.iter().filter(of_entry).filter(counts)).any(|row| retires(row, unit, damage))
                || whole(unit, damage)
        };
        damage.iter().any(|row| {
            at < instant(row)
                && row.damaged_unit.is_none_or(|unit| {
                    units.is_some_and(|(row_unit, payload_unit)| {
                        [row_unit, payload_unit].contains(&unit)
                            && !(unit == row_unit && retired(unit, row))
                    })
                })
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
        for (_, _, revoked) in &mut state.fills {
            revoked.push(Cover::All);
        }
        state.gone.clear();
        state.passed.clear();
        state.restored.clear();
        state.refused.clear();
        state.resumed = false;
        let covered = state.landings.iter().filter(|of| state.is_covered(of));
        state.spared = covered.map(|landing| landing.label).collect();
        state.owed.clear();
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
            if state.restored.contains(&held.label)
                || landing.is_some_and(|landing| state.spared.contains(&landing.label))
                || self.is_excused(number, &owed)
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
                if unanswered(row) || unit.from < self.started[state.tenure].at {
                    let cover = row.covers.unwrap_or(Cover::All);
                    let named = (state.landings.iter()).filter(|of| names(cover, of.version));
                    covered.spared.extend(named.map(|landing| landing.label));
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
                    return vec![state, covered];
                }
                return vec![covered];
            }
            (What::Lookup, Some(label)) => {
                let broken = self.look_up(unit, label, &state);
                state.fail_by(broken, unit);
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
                let captured = (0..self.held.len()).filter(is_held);
                state.captured.extend(captured.map(|held| (held, stood)));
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
            .any(|(_, _, revoked)| revoked.iter().any(|&cover| names(cover, row.version)));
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
        let lands = unanswered(row) && !state.seen.contains(&label);
        if !answered && (!lands || refusal.is_some()) {
            return vec![state];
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
        if answered {
            vec![landed]
        } else {
            vec![state, landed]
        }
    }

    /// Whether the state's tenure started from a cut and `landing` took hold
    /// below it, with the witness: no load can hold such an entry.
    fn is_live_only(&self, state: &State, landing: &Landing) -> bool {
        self.started[state.tenure].cut.is_some() && landing.witness && landing.tenure < state.tenure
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
        own.or_else(|| self.is_live_only(state, landing).then_some((LIVE_ONLY, 5)))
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
    /// The landings of the orders that break no rule.
    borne: Vec<(Label, Option<usize>)>,
    /// The lost entries of the orders that lose entries and break no other rule.
    doubts: Vec<Fault>,
}

impl Tally {
    fn count(&mut self, order: State) {
        let at = |fault: &Fault| fault.at;
        let first = order.faults.iter().copied().min_by_key(at);
        let further = |best: Option<Fault>| best.into_iter().chain(first).max_by_key(at);
        self.any = further(self.any);
        if order.faults.iter().all(|fault| !fault.own) {
            self.legal = further(self.legal);
        }
        if order.faults.is_empty() {
            self.passes = true;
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

/// The rule that the legal orders of `key`'s operations among `rows` break, with
/// the row that breaks it, or `None` where they bear the history out.
pub(super) fn definition(rows: &[Row], key: KeyId) -> Option<Fault> {
    let judge = Judge::of(rows, key);
    let mut tally = Tally::default();
    let mut placed = vec![None; judge.units.len()];
    judge.place(&mut placed, &State::default(), &mut tally);
    let first = rows.first().map(|row| (row.op, row.kind));
    tally.answer(first.unwrap_or((OpId(0), ActionKind::Restart)))
}
