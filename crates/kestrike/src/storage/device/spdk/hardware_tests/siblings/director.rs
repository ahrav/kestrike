use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::acts::{Kind, OF_A_KIND, SPAN_US};

pub(crate) const AGAIN_US: u64 = 120_000_000;
pub(crate) const CUTS: [u64; OF_A_KIND] = [1, 2, 3, 5, 8, 13, 21, 34, 55, 89];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Act {
    pub(crate) kind: Kind,
    pub(crate) owner: usize,
    pub(crate) cut: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Act(Act),
    Anew,
    Kill,
}

pub(crate) fn boot(owners: usize, carried: u64) -> Result<Vec<Step>, String> {
    if owners < 2 {
        return Err("the exercise takes two owners or more".to_owned());
    }
    if carried == 0 {
        return Err("the huge pages carry no end of a thread".to_owned());
    }
    let mut steps = Vec::new();
    let (mut acts, mut ends) = (0usize, 0u64);
    for cut in CUTS {
        for kind in Kind::ALL {
            if kind == Kind::End {
                if ends == carried {
                    steps.push(Step::Anew);
                    ends = 0;
                }
                ends += 1;
            }
            steps.push(Step::Act(Act {
                kind,
                owner: acts % owners,
                cut: (kind == Kind::End).then_some(cut),
            }));
            acts += 1;
        }
    }
    steps.push(Step::Kill);
    Ok(steps)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Shown {
    pub(crate) tenure: u64,
    pub(crate) serving_since_us: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Do {
    Act(Act),
    Line {
        act: Act,
        at_us: u64,
        tenure: u64,
        again: bool,
    },
    Anew,
    Kill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Ahead,
    Behind { at_us: u64, tenure: u64 },
    Over,
}

pub(crate) struct Director {
    steps: Vec<Step>,
    next: usize,
    state: State,
}

impl Director {
    pub(crate) fn resumed(steps: Vec<Step>, acts: usize) -> Result<Self, String> {
        let mut left = acts;
        let mut next = 0;
        while left > 0 {
            match steps.get(next) {
                Some(Step::Act(_)) => left -= 1,
                Some(Step::Anew) => {}
                Some(Step::Kill) | None => {
                    return Err(format!(
                        "the boot's record holds {acts} acts, past its order"
                    ));
                }
            }
            next += 1;
        }
        if acts > 0 && steps.get(next) == Some(&Step::Anew) {
            next += 1;
        }
        Ok(Self {
            steps,
            next,
            state: State::Ahead,
        })
    }

    pub(crate) fn over(&self) -> bool {
        self.state == State::Over
    }

    pub(crate) fn step(&mut self, now_us: u64, shown: &[Shown]) -> Option<Do> {
        let since = |owner: &Shown| owner.serving_since_us;
        match self.state {
            State::Over => None,
            State::Ahead => match *self.steps.get(self.next)? {
                Step::Anew => {
                    self.state = State::Over;
                    Some(Do::Anew)
                }
                Step::Kill => {
                    self.state = State::Over;
                    Some(Do::Kill)
                }
                Step::Act(act) => {
                    let steady = |owner: &Shown| {
                        since(owner).is_some_and(|since| now_us >= since.saturating_add(SPAN_US))
                    };
                    let tenure = shown.get(act.owner)?.tenure;
                    if !shown.iter().all(steady) {
                        return None;
                    }
                    let at_us = now_us;
                    self.state = State::Behind { at_us, tenure };
                    Some(Do::Act(act))
                }
            },
            State::Behind { at_us, tenure } => {
                let Some(Step::Act(act)) = self.steps.get(self.next).copied() else {
                    return None;
                };
                let acted = shown.get(act.owner)?;
                let again = acted.tenure > tenure && since(acted).is_some();
                let late = now_us >= at_us.saturating_add(AGAIN_US);
                if !late && !(again && now_us >= at_us.saturating_add(SPAN_US)) {
                    return None;
                }
                self.next += 1;
                self.state = match again {
                    true => State::Ahead,
                    false => State::Over,
                };
                Some(Do::Line {
                    act,
                    at_us,
                    tenure,
                    again,
                })
            }
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Lever {
    cut: AtomicU64,
    lost: AtomicBool,
    tenure: AtomicU64,
    since_us: AtomicU64,
}

impl Lever {
    pub(crate) fn act(&self, act: Act, stop: &AtomicBool) {
        match act.kind {
            Kind::Stop => stop.store(true, Ordering::Release),
            Kind::End => self.cut.store(act.cut.unwrap_or(1), Ordering::Release),
            Kind::Loss => self.lost.store(true, Ordering::Release),
        }
    }

    pub(crate) fn shown(&self) -> Shown {
        let since = self.since_us.load(Ordering::Acquire);
        Shown {
            tenure: self.tenure.load(Ordering::Acquire),
            serving_since_us: (since > 0).then_some(since),
        }
    }

    pub(crate) fn began(&self) -> u64 {
        self.since_us.store(0, Ordering::Release);
        self.tenure.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub(crate) fn serves(&self, now_us: u64) {
        let first = now_us.max(1);
        let _ = (self.since_us).compare_exchange(0, first, Ordering::AcqRel, Ordering::Acquire);
    }

    pub(crate) fn halted(&self) {
        self.since_us.store(0, Ordering::Release);
    }

    pub(crate) fn ended(&self) {
        self.halted();
        self.lost.store(false, Ordering::Release);
        self.cut.store(0, Ordering::Release);
    }

    pub(crate) fn lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }

    pub(crate) fn cut(&self) -> Option<u64> {
        let cut = self.cut.swap(0, Ordering::AcqRel);
        (cut > 0).then_some(cut)
    }
}
