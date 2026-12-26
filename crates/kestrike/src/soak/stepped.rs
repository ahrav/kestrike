//! Each [`Soak::now`](super::Soak) read returns the case clock's value in microseconds, then adds `step` with saturation at `u64::MAX`.

use std::cell::Cell;
use std::rc::Rc;

/// `last` records the latest clock reading; `marked` retains the first reading for which `mark` returned `true`.
#[derive(Debug)]
pub(crate) struct Trace {
    mark: fn() -> bool,
    marked: Cell<Option<u64>>,
    last: Cell<u64>,
}

impl Trace {
    pub(crate) fn of(mark: fn() -> bool) -> Rc<Self> {
        Rc::new(Self {
            mark,
            marked: Cell::new(None),
            last: Cell::new(0),
        })
    }

    pub(crate) fn marked(&self) -> Option<u64> {
        self.marked.get()
    }

    pub(crate) fn last(&self) -> u64 {
        self.last.get()
    }
}

#[derive(Debug)]
pub(crate) struct Stepped {
    at: Cell<u64>,
    step: u64,
    left: Cell<u64>,
    trace: Option<Rc<Trace>>,
}

impl Stepped {
    pub(crate) const READS: u64 = 1 << 22;

    pub(crate) fn still(at: u64) -> Self {
        Self::by(at, 0)
    }

    pub(crate) fn by(at: u64, step: u64) -> Self {
        Self {
            at: Cell::new(at),
            step,
            left: Cell::new(Self::READS),
            trace: None,
        }
    }

    pub(crate) fn within(self, reads: u64) -> Self {
        self.left.set(reads);
        self
    }

    pub(crate) fn traced(mut self, trace: &Rc<Trace>) -> Self {
        self.trace = Some(Rc::clone(trace));
        self
    }

    /// # Panics
    ///
    /// A read past the bound panics, failing the case if a wait keeps polling the clock.
    pub(crate) fn read(&self) -> u64 {
        let left = self.left.get().checked_sub(1);
        self.left
            .set(left.expect("the case's clock was read past its bound of reads"));
        let at = self.at.get();
        self.at.set(at.saturating_add(self.step));
        if let Some(trace) = &self.trace {
            trace.last.set(at);
            if trace.marked.get().is_none() && (trace.mark)() {
                trace.marked.set(Some(at));
            }
        }
        at
    }
}
