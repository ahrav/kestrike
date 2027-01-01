//! Every short history of one key across host loss, and every history one edit
//! away from a given one, for the comparison of the retention check with its
//! definition.

use super::ids::ClockSample;
use super::retention_notation::{Act, Op, Said, Step, VisibilityEnd};

/// What the operations ahead of the next one leave for it to name.
#[derive(Clone, Default)]
struct Ahead {
    steps: Vec<Step>,
    /// The labels with a publication: the first of a history is A's.
    published: [bool; 2],
    /// The version of the last publication; each has its own.
    version: u64,
    captured: [bool; 2],
    activated: bool,
    earlier_lapsed: u64,
    /// The samples of the current tenure that passed a deadline, and those of the first
    /// one where an activation stands behind it.
    lapsed: u64,
}

const fn plain(act: Act, label: usize) -> Op {
    Op {
        act,
        label,
        versions: (0, 0),
        said: Said::Acknowledged,
        witness: false,
        clock: None,
        deadline: None,
        unplaced: false,
        tenure: None,
        cut: 0,
        second_units: false,
    }
}

impl Ahead {
    fn with(&self, op: Op) -> Self {
        let mut next = self.clone();
        next.steps.push(Step::Whole(op));
        next
    }

    /// Each history that one more operation makes of this one. A tenure's clock
    /// stands at second 1, a publication's deadline is second 5, and an expiry
    /// or a lookup past the deadline samples second 9; behind that sample the
    /// tenure's next seconds are 11, 15 and 19. A miss reads either second, and the
    /// earlier tenure answers one past the deadline behind the activation.
    fn next(&self, visit: &mut impl FnMut(Self)) {
        let base = 10 * self.lapsed;
        let mut miss = plain(Act::Miss, 0);
        miss.clock = Some(ClockSample::Seconds(base + 1));
        visit(self.with(miss));
        miss.clock = Some(ClockSample::Seconds(base + 9));
        let mut next = self.with(miss);
        next.lapsed += 1;
        visit(next);
        if self.activated {
            miss.clock = Some(ClockSample::Seconds(10 * self.earlier_lapsed + 9));
            miss.tenure = Some(0);
            let mut next = self.with(miss);
            next.earlier_lapsed += 1;
            visit(next);
        }
        for label in 0..2 {
            if label == 1 && !self.published[0] {
                break;
            }
            for witness in [false, true] {
                for said in [Said::Acknowledged, Said::TimedOut] {
                    let mut op = plain(Act::Publish, label);
                    op.versions = (self.version + 1, self.version + 1);
                    op.witness = witness;
                    op.said = said;
                    op.deadline = Some(base + 5);
                    let mut next = self.with(op);
                    next.version += 1;
                    next.published[label] = true;
                    visit(next);
                }
            }
        }
        if !self.published[0] {
            return;
        }
        for said in [Said::Acknowledged, Said::TimedOut] {
            for version in 0..=self.version {
                let mut op = plain(Act::Cover, 0);
                op.versions = (version, version);
                op.said = said;
                if version == 0 {
                    op.act = Act::CoverPresent;
                }
                visit(self.with(op));
            }
        }
        for label in (0..2).filter(|&label| self.published[label]) {
            for end in [
                VisibilityEnd::Eviction,
                VisibilityEnd::Expiry,
                VisibilityEnd::Grace,
                VisibilityEnd::Collateral,
            ] {
                visit(self.with(plain(Act::Ended(end), label)));
            }
            visit(self.with(plain(Act::Evict, label)));
            for act in [Act::Expire, Act::Lapsed] {
                let mut op = plain(act, label);
                op.clock = Some(ClockSample::Seconds(base + 9));
                let mut next = self.with(op);
                next.lapsed += 1;
                visit(next);
            }
            let uses: &[Act] = if self.activated {
                &[Act::Hit, Act::Collide]
            } else {
                &[Act::Hit]
            };
            for &act in uses {
                let mut op = plain(act, label);
                op.clock = Some(ClockSample::Seconds(base + 1));
                visit(self.with(op));
            }
        }
        for label in (0..2).filter(|&label| self.captured[label]) {
            visit(self.with(plain(Act::PayloadDamage, label)));
            visit(self.with(plain(Act::RowDamage, label)));
            if self.activated {
                visit(self.with(plain(Act::Restore, label)));
            }
        }
    }

    /// This history with the cut's captures behind it, for each choice of the
    /// published labels.
    fn capture(&self, visit: &mut impl FnMut(Self)) {
        for chosen in [[true, false], [false, true], [true, true]] {
            if (0..2).any(|label| chosen[label] && !self.published[label]) {
                continue;
            }
            let mut next = self.clone();
            next.captured = chosen;
            for label in (0..2).filter(|&label| chosen[label]) {
                next.steps.push(Step::Whole(plain(Act::Capture, label)));
            }
            visit(next);
        }
    }

    /// Each history of `left` more operations behind this one.
    fn extend(&self, left: usize, visit: &mut impl FnMut(&[Step])) {
        if left == 0 {
            visit(&self.steps);
            each_open(&self.steps, visit);
            return;
        }
        if self.captured == [false; 2] {
            self.capture(&mut |next| next.extend(left, visit));
        } else if !self.activated {
            let mut next = self.with(plain(Act::Activate, 0));
            next.activated = true;
            next.earlier_lapsed = next.lapsed;
            next.lapsed = 0;
            next.extend(left - 1, visit);
        }
        if self.activated || left > 1 {
            self.next(&mut |next| next.extend(left - 1, visit));
        }
    }
}

/// Visits each history of one takeover in `operations` operations: with none open
/// across another, and with each one that has an interval open across the step
/// behind it. An end is open across the two behind it as well. A publication, an
/// invalidation, an end, a lookup, a restore, a
/// damage row and the activation count, and a capture does not.
///
/// The alphabet leaves out these shapes, which named histories hold:
///
/// - a cover ahead of every publication, and one of a later version or of several;
/// - a collision ahead of the takeover, damage ahead of the cut, and a restore of a
///   label that the cut lacks;
/// - a second takeover, a second cut, and a second capture of a label;
/// - a capture that timed out, a lookup that got no reply or a refusal, a request
///   that was refused, and a clock that read unavailable;
/// - a fill apart from its publication, a request with no recorded target, and a row
///   other than that one miss that a tenure records behind a later activation;
/// - two operations open at once, and one open across more steps than these;
/// - a drop of a cut, a refused load and a start from no cut;
/// - a label of the other key, and a label's second pair of units;
/// - a publication with no deadline;
/// - an operation that begins between two captures of one cut;
/// - a publication with a clock sample or with a deadline at another offset, and
///   a lookup at a second other than the fixed ones.
pub(super) fn each(operations: usize, visit: &mut impl FnMut(&[Step])) {
    Ahead::default().extend(operations, visit);
}

/// Visits `steps` with each one operation of an interval open across the step
/// behind it, and with each end open across the two behind it.
fn each_open(steps: &[Step], visit: &mut impl FnMut(&[Step])) {
    for at in 0..steps.len().saturating_sub(1) {
        let Step::Whole(op) = steps[at] else { continue };
        if op.act.is_instant() {
            continue;
        }
        let ends = matches!(op.act, Act::Ended(_) | Act::Evict | Act::Expire);
        let last = at + 2 + usize::from(ends);
        for shut in at + 2..=last.min(steps.len()) {
            let mut open = steps.to_vec();
            open[at] = Step::Open(1, op);
            open.insert(shut, Step::Shut(1));
            visit(&open);
        }
    }
}

/// Visits each history that is one edit away from `steps`: one operation left
/// out, one doubled, one step past its neighbour, one witness turned or one
/// outcome of a publication, an invalidation or a miss. A capture moves and is
/// neither left out nor doubled. An edit that leaves an activation ahead of every
/// capture of its cut, or a row ahead of the activation of the tenure that its mark
/// names, is passed over. One edit can change nothing, and two can
/// give one history.
pub(super) fn each_edit(steps: &[Step], visit: &mut impl FnMut(&[Step])) {
    let visit = &mut |edited: &[Step]| {
        let recorded = edited.iter().enumerate().all(|(at, step)| {
            let (Step::Whole(op) | Step::Open(_, op)) = step else {
                return true;
            };
            let starts = |ahead: &&Step| {
                matches!(ahead, Step::Whole(other) if matches!(other.act, Act::Activate | Act::ColdStart))
            };
            let started = edited[..at].iter().filter(starts).count() as u64;
            if op.tenure.is_some_and(|tenure| tenure > started) {
                return false;
            }
            let captures = |ahead: &Step| {
                matches!(ahead, Step::Whole(other) if other.act == Act::Capture
                    && other.said == Said::Acknowledged
                    && other.cut == op.cut)
            };
            op.act != Act::Activate || edited[..at].iter().any(captures)
        });
        if recorded {
            visit(edited);
        }
    };
    for at in 0..steps.len() {
        if at > 0 {
            let mut moved = steps.to_vec();
            moved.swap(at - 1, at);
            visit(&moved);
        }
        let (Step::Whole(op) | Step::Open(_, op)) = steps[at] else {
            continue;
        };
        // The operation's last step, where it has one.
        let end = match steps[at] {
            Step::Open(name, _) => steps.iter().position(|step| *step == Step::Shut(name)),
            _ => Some(at),
        };
        if op.act != Act::Capture {
            let mut out = steps.to_vec();
            if let Some(end) = end.filter(|&end| end > at) {
                out.remove(end);
            }
            out.remove(at);
            visit(&out);
            let mut twice = steps.to_vec();
            twice.insert(end.map_or(steps.len(), |end| end + 1), Step::Whole(op));
            visit(&twice);
        }
        let publishes = matches!(op.act, Act::Publish | Act::Settle);
        let mut turned = Vec::new();
        if publishes {
            let witness = !op.witness;
            turned.push(Op { witness, ..op });
        }
        if publishes || matches!(op.act, Act::Cover | Act::CoverPresent | Act::Miss) {
            let said = match op.said {
                Said::TimedOut => Said::Acknowledged,
                Said::Acknowledged | Said::Refused => Said::TimedOut,
            };
            turned.push(Op { said, ..op });
        }
        for op in turned {
            let mut other = steps.to_vec();
            other[at] = match steps[at] {
                Step::Open(name, _) => Step::Open(name, op),
                _ => Step::Whole(op),
            };
            visit(&other);
        }
    }
}
