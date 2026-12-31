//! Every short history of one key across host loss, for the comparison of the
//! retention check with its definition.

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
    /// The samples of the current tenure that passed a deadline.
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
    /// tenure's next seconds are 11, 15 and 19.
    fn next(&self, visit: &mut impl FnMut(Self)) {
        let base = 10 * self.lapsed;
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
                op.clock = Some(base + 9);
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
                op.clock = Some(base + 1);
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
/// behind it. A publication, an invalidation, an end, a lookup, a restore, a
/// damage row and the activation count, and a capture does not.
pub(super) fn each(operations: usize, visit: &mut impl FnMut(&[Step])) {
    Ahead::default().extend(operations, visit);
}

/// Visits `steps` with each one operation of an interval open across the step
/// behind it.
fn each_open(steps: &[Step], visit: &mut impl FnMut(&[Step])) {
    for at in 0..steps.len().saturating_sub(1) {
        let Step::Whole(op) = steps[at] else { continue };
        if op.act.is_instant() {
            continue;
        }
        let mut open = steps.to_vec();
        open[at] = Step::Open(1, op);
        open.insert(at + 2, Step::Shut(1));
        visit(&open);
    }
}
