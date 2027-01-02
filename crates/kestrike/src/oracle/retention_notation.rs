//! A short notation for histories of one key across host loss, which the
//! retention check and its definition are held against. A history is a line of
//! steps with a space between two of them, in recorded order.
//!
//! | Step | Operation |
//! |---|---|
//! | `A3` | a fill of label A and its publication at version 3 |
//! | `fA`, `pA3` | the fill alone; the publication of that fill |
//! | `x3`, `x3-5`, `x*` | an invalidation of version 3, of 3 to 5, of no named version |
//! | `eA`, `dA` | an eviction and an expiry of A |
//! | `neA`, `nxA`, `ngA`, `ncA` | A's visibility end by eviction, by expiry, by the end of a grace, by a collision's collateral |
//! | `hA`, `oA`, `m` | a lookup that hits A, one that finds A past its deadline, one that misses |
//! | `jA` | a lookup of the other key that acquires A as its colliding candidate |
//! | `0<A` | cut 0 captures A |
//! | `T<0`, `T` | the next tenure activates from cut 0, or from none |
//! | `D0`, `L0` | the last tenure gives up cut 0, which its load refused; its load of cut 0 refuses whole and names the unit of a journal block |
//! | `rA` | the tenure restores A from its cut |
//! | `uA`, `qA`, `J` | damage of A's payload unit, of its row unit, of that journal block's unit |
//! | `bA` | a fact row that binds A: no invalidation ahead of it took A out |
//! | `XA` | a fact row that excludes A and names no frozen identity: a page holds A's cover |
//!
//! Behind an operation stand its marks:
//!
//! | Mark | Of | It says |
//! |---|---|---|
//! | `w` | a publication | the script's provider witness |
//! | `?` | a publication, an invalidation, `m`, a capture | the outcome timed out, so a capture is none and `m` is a lookup with no reply |
//! | `!` | a publication, an invalidation, `m` | the cache refused it: the lookup's reply is that it was contended |
//! | `@5` | a publication, a lookup, `dA` | a clock sample of second 5; a lookup or `dA` with no such mark samples second 1 |
//! | `@-` | a publication, an invalidation | the clock read unavailable |
//! | `<9` | a publication | a deadline at second 9 |
//! | `~` | a publication, an invalidation | the request did not record its target tenure |
//! | `+` | a capture, a damage | A's second pair of units in place of its first |
//!
//! On another operation a mark would stand in no row, so [`rows`] refuses it, and
//! [`steps`] a mark that another one overwrites, as in `A1?!`, or one behind a closing
//! token. Ahead of an operation but an activation, `0'` says that tenure 0 recorded it
//! behind a later activation, as in `0'hA`. A capture can be written so too, as in
//! `0'1<A`, and the definition judges it by the order of the tenures: it stands ahead of
//! everything that a later tenure did. `(1x3?` opens an operation that `)1` closes, or the
//! history's end. A hit, `hA` or `jA`, has the row of its release behind it, and no other
//! operation has one. A and B are the labels of the judged key, C is one of the other key.

use super::action::ActionKind;
use super::coverage::Cover;
use super::evidence::DurableFact;
use super::golden::{A, ACK, B, BODY, C, CONTENDED, J, K, MISSING, RECOVERED, REFUSED};
use super::history::History;
use super::ids::{ClockSample, CutId, KeyId, Label, OpId, Tenure};
use super::outcome::{LoadCause, NoInformation, Outcome, VisibilityCause};
use super::row::Row;
use super::script::{Open, Script};
use super::tenure::Place;
use std::mem::replace;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Act {
    Publish,
    Fill,
    Settle,
    Cover,
    CoverPresent,
    Evict,
    Expire,
    Ended(VisibilityEnd),
    Hit,
    Lapsed,
    Miss,
    Collide,
    Capture,
    Activate,
    ColdStart,
    Drop,
    RefuseLoad,
    Restore,
    PayloadDamage,
    RowDamage,
    JournalDamage,
    Bind,
    Exclude,
}

impl Act {
    /// Whether the operation has no interval, so nothing opens it.
    pub(super) const fn is_instant(self) -> bool {
        matches!(
            self,
            Self::Fill
                | Self::Capture
                | Self::Activate
                | Self::ColdStart
                | Self::Drop
                | Self::RefuseLoad
                | Self::PayloadDamage
                | Self::RowDamage
                | Self::JournalDamage
                | Self::Bind
                | Self::Exclude
        )
    }
}

/// The four causes of a visibility end, in the order of their marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum VisibilityEnd {
    Eviction,
    Expiry,
    Grace,
    Collateral,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Said {
    Acknowledged,
    TimedOut,
    Refused,
}

/// One operation. `label` is 0 for A, 1 for B and 2 for C, `versions` a
/// publication's version twice or an invalidation's interval, `cut` the cut that a
/// capture or an activation names, and `second_units` says that a capture or a
/// damage names the second of the label's two pairs of units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Op {
    pub(super) act: Act,
    pub(super) label: usize,
    pub(super) versions: (u64, u64),
    pub(super) said: Said,
    pub(super) witness: bool,
    pub(super) clock: Option<ClockSample>,
    pub(super) deadline: Option<u64>,
    pub(super) unplaced: bool,
    pub(super) tenure: Option<u64>,
    pub(super) cut: u64,
    pub(super) second_units: bool,
}

impl Op {
    /// Whether each mark belongs to the operation, so that it stands in a row.
    fn is_marked_rightly(&self) -> bool {
        let publishes = matches!(self.act, Act::Publish | Act::Settle);
        let effect = publishes || matches!(self.act, Act::Cover | Act::CoverPresent);
        let looks_up = matches!(self.act, Act::Hit | Act::Lapsed | Act::Miss | Act::Collide);
        let on_units = matches!(self.act, Act::Capture | Act::PayloadDamage | Act::RowDamage);
        let said = match self.said {
            Said::Acknowledged => true,
            Said::TimedOut => effect || matches!(self.act, Act::Miss | Act::Capture),
            Said::Refused => effect || self.act == Act::Miss,
        };
        let clock = match self.clock {
            None => true,
            Some(ClockSample::Seconds(_)) => publishes || looks_up || self.act == Act::Expire,
            Some(ClockSample::Unavailable) => effect,
        };
        said && clock
            && (publishes || !(self.witness || self.deadline.is_some()))
            && (effect || !self.unplaced)
            && (on_units || !self.second_units)
            && (self.act != Act::Activate || self.tenure.is_none())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Step {
    Whole(Op),
    Open(u8, Op),
    Shut(u8),
}

const LABELS: [(KeyId, Label, &str); 3] = [(K, A, "A"), (K, B, "B"), (J, C, "C")];

const ENDS: [(VisibilityEnd, char, VisibilityCause); 4] = [
    (VisibilityEnd::Eviction, 'e', VisibilityCause::Eviction),
    (VisibilityEnd::Expiry, 'x', VisibilityCause::Expiry),
    (VisibilityEnd::Grace, 'g', VisibilityCause::GraceEnd),
    (
        VisibilityEnd::Collateral,
        'c',
        VisibilityCause::CollisionCollateral,
    ),
];

/// What is left of one step's text.
struct Rest<'t>(&'t str);

impl Rest<'_> {
    fn take(&mut self, mark: char) -> bool {
        let rest = self.0.strip_prefix(mark);
        self.0 = rest.unwrap_or(self.0);
        rest.is_some()
    }

    fn number(&mut self) -> Option<u64> {
        let digits = self.0.len()
            - self
                .0
                .trim_start_matches(|c: char| c.is_ascii_digit())
                .len();
        let (number, rest) = self.0.split_at(digits);
        self.0 = rest;
        number.parse().ok()
    }

    fn label(&mut self) -> usize {
        (0..LABELS.len())
            .find(|&label| self.take(['A', 'B', 'C'][label]))
            .unwrap_or_else(|| panic!("no label at {:?}", self.0))
    }
}

/// The operation that `rest` opens with, with none of its marks read.
fn head(rest: &mut Rest<'_>) -> Op {
    let mut op = Op {
        act: Act::Publish,
        label: 0,
        versions: (0, 0),
        said: Said::Acknowledged,
        witness: false,
        clock: None,
        deadline: None,
        unplaced: false,
        tenure: None,
        cut: 0,
        second_units: false,
    };
    let mut number = rest.number();
    if rest.take('\'') {
        op.tenure = Some(number.expect("a tenure's mark names the tenure"));
        number = rest.number();
    }
    if let Some(cut) = number {
        assert!(rest.take('<'), "no operation at {:?}", rest.0);
        op.act = Act::Capture;
        op.cut = cut;
        op.label = rest.label();
        return op;
    }
    let labelled = [
        ('f', Act::Fill),
        ('p', Act::Settle),
        ('e', Act::Evict),
        ('d', Act::Expire),
        ('h', Act::Hit),
        ('o', Act::Lapsed),
        ('j', Act::Collide),
        ('r', Act::Restore),
        ('u', Act::PayloadDamage),
        ('q', Act::RowDamage),
        ('b', Act::Bind),
        ('X', Act::Exclude),
    ];
    if rest.take('T') {
        op.act = Act::ColdStart;
        if rest.take('<') {
            op.act = Act::Activate;
            op.cut = rest.number().expect("an activation names its cut");
        }
    } else if rest.take('D') {
        op.act = Act::Drop;
        op.cut = rest.number().expect("a drop names its cut");
    } else if rest.take('L') {
        op.act = Act::RefuseLoad;
        op.cut = rest.number().expect("a refused load names its cut");
    } else if rest.take('J') {
        op.act = Act::JournalDamage;
    } else if rest.take('x') {
        op.act = Act::CoverPresent;
        if !rest.take('*') {
            op.act = Act::Cover;
            let lo = rest.number().expect("an invalidation names a version");
            let hi = if rest.take('-') {
                rest.number().expect("an interval names its last version")
            } else {
                lo
            };
            op.versions = (lo, hi);
        }
    } else if rest.take('m') {
        op.act = Act::Miss;
    } else if rest.take('n') {
        let end = ENDS.iter().find(|end| rest.take(end.1));
        op.act = Act::Ended(end.expect("a visibility end names its cause").0);
        op.label = rest.label();
    } else {
        let act = labelled.iter().find(|&&(mark, _)| rest.take(mark));
        op.act = act.map_or(Act::Publish, |act| act.1);
        op.label = rest.label();
    }
    if matches!(op.act, Act::Publish | Act::Settle) {
        let version = rest.number().expect("a publication carries a version");
        op.versions = (version, version);
    }
    op
}

fn step(text: &str) -> Step {
    let mut rest = Rest(text);
    let shut = rest.take(')');
    let open = shut || rest.take('(');
    let mut name = None;
    if open {
        let (digit, behind) = rest.0.split_at(1);
        name = Some(digit.parse().expect("an open operation has a digit"));
        rest.0 = behind;
    }
    if let (true, Some(name)) = (shut, name) {
        assert!(rest.0.is_empty(), "a mark behind a closing token in {text}");
        return Step::Shut(name);
    }
    let mut op = head(&mut rest);
    while !rest.0.is_empty() {
        let free = if rest.take('w') {
            !replace(&mut op.witness, true)
        } else if rest.take('?') {
            replace(&mut op.said, Said::TimedOut) == Said::Acknowledged
        } else if rest.take('!') {
            replace(&mut op.said, Said::Refused) == Said::Acknowledged
        } else if rest.take('~') {
            !replace(&mut op.unplaced, true)
        } else if rest.take('+') {
            !replace(&mut op.second_units, true)
        } else if rest.take('@') {
            let clock = if rest.take('-') {
                ClockSample::Unavailable
            } else {
                ClockSample::Seconds(rest.number().expect("a sample names its second"))
            };
            op.clock.replace(clock).is_none()
        } else {
            assert!(rest.take('<'), "no mark at {:?} of {text}", rest.0);
            let second = rest.number().expect("a deadline names its second");
            op.deadline.replace(second).is_none()
        };
        assert!(free, "a mark overwrites another one in {text}");
    }
    name.map_or(Step::Whole(op), |name| Step::Open(name, op))
}

/// The steps of `text`.
///
/// # Panics
///
/// Panics where `text` is no line of the notation.
pub(super) fn steps(text: &str) -> Vec<Step> {
    text.split_whitespace().map(step).collect()
}

/// `steps` as a line of the notation.
pub(super) fn line(steps: &[Step]) -> String {
    let shown = steps.iter().map(|step| match step {
        Step::Whole(op) => shown(op),
        Step::Open(name, op) => format!("({name}{}", shown(op)),
        Step::Shut(name) => format!("){name}"),
    });
    shown.collect::<Vec<_>>().join(" ")
}

fn shown(op: &Op) -> String {
    let label = LABELS[op.label].2;
    let (lo, hi) = op.versions;
    let head = match op.act {
        Act::Publish => format!("{label}{lo}"),
        Act::Settle => format!("p{label}{lo}"),
        Act::Fill => format!("f{label}"),
        Act::Cover if lo == hi => format!("x{lo}"),
        Act::Cover => format!("x{lo}-{hi}"),
        Act::CoverPresent => "x*".to_string(),
        Act::Evict => format!("e{label}"),
        Act::Expire => format!("d{label}"),
        Act::Ended(end) => {
            let cause = ENDS
                .iter()
                .find(|known| known.0 == end)
                .map_or(' ', |end| end.1);
            format!("n{cause}{label}")
        }
        Act::Hit => format!("h{label}"),
        Act::Lapsed => format!("o{label}"),
        Act::Miss => "m".to_string(),
        Act::Collide => format!("j{label}"),
        Act::Capture => format!("{}<{label}", op.cut),
        Act::Activate => format!("T<{}", op.cut),
        Act::ColdStart => "T".to_string(),
        Act::Drop => format!("D{}", op.cut),
        Act::RefuseLoad => format!("L{}", op.cut),
        Act::JournalDamage => "J".to_string(),
        Act::Restore => format!("r{label}"),
        Act::PayloadDamage => format!("u{label}"),
        Act::RowDamage => format!("q{label}"),
        Act::Bind => format!("b{label}"),
        Act::Exclude => format!("X{label}"),
    };
    let tenure = op
        .tenure
        .map_or(String::new(), |tenure| format!("{tenure}'"));
    let witness = if op.witness { "w" } else { "" };
    let said = match op.said {
        Said::Acknowledged => "",
        Said::TimedOut => "?",
        Said::Refused => "!",
    };
    let unplaced = if op.unplaced { "~" } else { "" };
    let units = if op.second_units { "+" } else { "" };
    let clock = match op.clock {
        None => String::new(),
        Some(ClockSample::Seconds(second)) => format!("@{second}"),
        Some(ClockSample::Unavailable) => "@-".to_string(),
    };
    let deadline = op
        .deadline
        .map_or(String::new(), |second| format!("<{second}"));
    format!("{tenure}{head}{units}{witness}{said}{unplaced}{clock}{deadline}")
}

/// The unit of the journal block that each refused load names.
const JOURNAL: u32 = 90;

const TIMED_OUT: Outcome = Outcome::NoInformation(NoInformation::TimedOut);

const fn tenure(g: u64) -> Tenure {
    Tenure { g, a: 0 }
}

/// The row unit and the payload unit that `op` names: each label has two pairs.
const fn units(op: Op) -> (u32, u32) {
    let first = 4 * op.label as u32 + if op.second_units { 2 } else { 0 };
    (first, first + 1)
}

struct Recording {
    script: Script,
    /// The last fill of each label that no publication has taken.
    fills: [Option<OpId>; 3],
    /// The cut of each activated tenure, in order, and none where no cut started it.
    cuts: Vec<Option<CutId>>,
    /// The cut of each restore, which the script's own opening leaves out.
    restores: Vec<(OpId, CutId)>,
    /// The captures that timed out, whose outcome the script's own row leaves out.
    uncaptured: Vec<OpId>,
}

impl Recording {
    /// Records `op` where it has no interval; `false` where it has one.
    fn instant(&mut self, op: Op) -> bool {
        let (key, label, _) = LABELS[op.label];
        let s = &mut self.script;
        match op.act {
            Act::Fill => self.fills[op.label] = Some(s.fill(key, label, BODY)),
            Act::Capture => {
                let id = s.captured(RECOVERED, (key, label), CutId(op.cut), units(op));
                if op.said == Said::TimedOut {
                    self.uncaptured.push(id);
                }
            }
            Act::Activate | Act::ColdStart => {
                let cut = (op.act == Act::Activate).then_some(CutId(op.cut));
                self.cuts.push(cut);
                let next = tenure(self.cuts.len() as u64);
                s.activate(RECOVERED, Some(next), cut);
            }
            Act::Drop => {
                let last = (tenure(self.cuts.len() as u64), CutId(op.cut));
                s.dropped(RECOVERED, last, LoadCause::Saved);
            }
            Act::RefuseLoad => {
                let last = (tenure(self.cuts.len() as u64), CutId(op.cut));
                s.load_refused(RECOVERED, last, JOURNAL);
            }
            Act::JournalDamage => s.damaged(RECOVERED, Some(JOURNAL)),
            Act::RowDamage => s.damaged(RECOVERED, Some(units(op).0)),
            Act::PayloadDamage => s.damaged(RECOVERED, Some(units(op).1)),
            Act::Bind => s.fact(RECOVERED, key, label, DurableFact::Binding),
            Act::Exclude => s.fact(RECOVERED, key, label, DurableFact::RecoveryExclusion),
            _ => return false,
        }
        true
    }

    /// Opens `op`, or `None` where it has no interval, publishes from no fill
    /// or restores in a tenure that no cut started.
    fn open(&mut self, op: Op) -> Option<Open> {
        let (key, label, _) = LABELS[op.label];
        let s = &mut self.script;
        let clock = op.clock.unwrap_or(ClockSample::Seconds(1));
        if op.witness {
            s.untrusted_next(key);
        }
        let mut open = match op.act {
            Act::Publish => s.begin_publish(key, label, BODY, op.deadline),
            Act::Settle => {
                let fill = self.fills[op.label].take()?;
                s.open(fill, ActionKind::Publish, key, Some(label))
            }
            Act::Cover | Act::CoverPresent => s.begin_invalidate(K),
            Act::Evict => s.begin_evict(key, label),
            Act::Expire => {
                let ClockSample::Seconds(second) = clock else {
                    return None;
                };
                s.begin_expire(key, label, second)
            }
            Act::Ended(end) => {
                let cause = ENDS.iter().find(|known| known.0 == end)?.2;
                s.begin_ended(key, label, cause)
            }
            Act::Hit | Act::Lapsed => s.begin_lookup(key, clock),
            Act::Miss => s.begin_lookup(K, clock),
            Act::Collide => s.begin_lookup(J, clock),
            Act::Restore => {
                let at = op.tenure.unwrap_or(self.cuts.len() as u64);
                let cut = (*self.cuts.get(usize::try_from(at).ok()?.checked_sub(1)?)?)?;
                let id = OpId(1_000 + self.restores.len() as u32);
                self.restores.push((id, cut));
                s.open(id, ActionKind::Restore, key, Some(label))
            }
            _ => return None,
        };
        match op.act {
            Act::Publish | Act::Settle => {
                open.set_version(op.versions.0);
                if let Some(second) = op.deadline {
                    open.set_deadline(second);
                }
            }
            Act::Cover => {
                let (lo, hi) = op.versions;
                open.set_covers(Cover::Range { lo, hi });
            }
            Act::Collide => open.set_candidate(key),
            _ => {}
        }
        if let Some(clock) = op.clock {
            open.set_clock(clock);
        }
        if op.unplaced {
            open.set_target(Place::AtLeast(Tenure::INITIAL));
        }
        Some(open)
    }

    fn shut(&mut self, op: Op, open: Open) {
        let (_, label, _) = LABELS[op.label];
        let s = &mut self.script;
        let (outcome, held) = match op.act {
            Act::Publish | Act::Settle | Act::Cover | Act::CoverPresent => {
                match op.said {
                    Said::Acknowledged => s.close(open, Some(ACK)),
                    Said::TimedOut => s.close_custody(open, TIMED_OUT),
                    Said::Refused => s.close(open, Some(REFUSED)),
                };
                return;
            }
            Act::Hit | Act::Collide => (Outcome::Hit, Some(label)),
            Act::Lapsed => (Outcome::Expired, Some(label)),
            Act::Miss => match op.said {
                Said::Acknowledged => (MISSING, None),
                Said::TimedOut => (TIMED_OUT, None),
                Said::Refused => (CONTENDED, None),
            },
            _ => {
                s.close(open, None);
                return;
            }
        };
        let id = s.end_lookup(open, outcome, held);
        if outcome == Outcome::Hit {
            let asked = if op.act == Act::Collide {
                J
            } else {
                LABELS[op.label].0
            };
            s.release_key(id, asked);
        }
    }

    fn record(&mut self, op: Op) -> Option<()> {
        if !self.instant(op) {
            let open = self.open(op)?;
            self.shut(op, open);
        }
        Some(())
    }
}

/// The rows of `steps` in recorded order, with every operation that they leave
/// open closed at their end. `None` where they are no script: a mark does not
/// belong to its operation, a step closes an operation that is not open or opens a
/// name twice, a publication has no fill, or a tenure that no cut started restores.
pub(super) fn rows(steps: &[Step]) -> Option<Vec<Row>> {
    let mut recording = Recording {
        script: Script::new(),
        fills: [None; 3],
        cuts: Vec::new(),
        restores: Vec::new(),
        uncaptured: Vec::new(),
    };
    let mut held: Vec<(u8, Op, Open)> = Vec::new();
    for step in steps {
        let tagged = match step {
            Step::Whole(op) | Step::Open(_, op) if !op.is_marked_rightly() => return None,
            Step::Whole(op) | Step::Open(_, op) => op.tenure.map(tenure),
            Step::Shut(_) => None,
        };
        recording.script.in_tenure(tagged);
        match *step {
            Step::Whole(op) => recording.record(op)?,
            Step::Open(name, op) => {
                if held.iter().any(|open| open.0 == name) {
                    return None;
                }
                held.push((name, op, recording.open(op)?));
            }
            Step::Shut(name) => {
                let at = held.iter().position(|open| open.0 == name)?;
                let (_, op, open) = held.remove(at);
                recording.shut(op, open);
            }
        }
    }
    recording.script.in_tenure(None);
    for (_, op, open) in held {
        recording.shut(op, open);
    }
    let mut rows = recording.script.finish().rows().to_vec();
    for row in &mut rows {
        let cut = recording.restores.iter().find(|&&(id, _)| id == row.op);
        row.cut = row.cut.or(cut.map(|&(_, cut)| cut));
        if recording.uncaptured.contains(&row.op) {
            row.outcome = Some(TIMED_OUT);
        }
    }
    Some(rows)
}

/// A sealed history that stores `rows` in their order.
pub(super) fn stored<'r>(rows: impl IntoIterator<Item = &'r Row>) -> History {
    let mut history = History::new();
    for row in rows {
        history.push(row.clone());
    }
    history.seal();
    history
}
