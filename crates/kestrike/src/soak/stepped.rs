//! Each [`Soak::now`](super::Soak) read returns the case clock's value in microseconds, then adds `step` with saturation at `u64::MAX`.

use std::cell::Cell;

#[derive(Debug)]
pub(crate) struct Stepped {
    at: Cell<u64>,
    step: u64,
    left: Cell<u64>,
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
        }
    }

    pub(crate) fn within(self, reads: u64) -> Self {
        self.left.set(reads);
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
        at
    }

    pub(crate) fn reads_left(&self) -> u64 {
        self.left.get()
    }
}
