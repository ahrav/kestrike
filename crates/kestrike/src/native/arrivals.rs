use std::ptr;

use spdk_sys as sys;

use crate::storage::prefetch::{self, LINE};

const ENTRY: usize = 16;
const LINES: usize = 4;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Arrivals {
    ring: *const u8,
    span: usize,
    next: usize,
}

impl Arrivals {
    pub(crate) const UNKNOWN: Self = Self::at(ptr::null(), 0);

    pub(crate) const fn at(ring: *const u8, depth: u16) -> Self {
        let whole = depth.is_power_of_two();
        Self {
            ring: if whole { ring } else { ptr::null() },
            span: depth as usize * ENTRY,
            next: 0,
        }
    }

    pub(crate) fn of(port: u16, depth: u16) -> Self {
        let bytes = usize::from(depth) * ENTRY;
        // SAFETY: the port has started, so the DPDK environment is initialized.
        let ring = unsafe { sys::spdk_sys_eth_receive_completions(port, bytes) };
        Self::at(ring.cast_const().cast(), depth)
    }

    #[inline(always)]
    pub(crate) fn hint(&self) {
        if self.ring.is_null() {
            return;
        }
        for line in 0..LINES {
            let at = self.next.wrapping_add(line * LINE) & (self.span - 1);
            prefetch::hint_read(self.ring.wrapping_add(at));
        }
    }

    #[inline(always)]
    pub(crate) fn took(&mut self, frames: usize) {
        self.next = self.next.wrapping_add(frames * ENTRY);
    }
}

#[cfg(test)]
mod tests {
    use super::{Arrivals, ENTRY, LINE};
    use crate::storage::prefetch::HINT_LOG;

    const RING: usize = 0x10_0000;
    const DEPTH: u16 = 512;

    fn hinted(arrivals: &Arrivals) -> Vec<usize> {
        HINT_LOG.set(Some(Vec::new()));
        arrivals.hint();
        let log = HINT_LOG.take().unwrap();
        assert!(log.iter().all(|&(_, for_store)| !for_store));
        log.iter().map(|&(at, _)| (at - RING) / LINE).collect()
    }

    #[test]
    fn the_hints_name_the_line_of_the_next_entry_and_the_three_behind_it_around_the_ring() {
        let mut arrivals = Arrivals::at(std::ptr::without_provenance(RING), DEPTH);
        assert_eq!(hinted(&arrivals), [0, 1, 2, 3]);
        arrivals.took(3);
        assert_eq!(
            hinted(&arrivals),
            [0, 1, 2, 3],
            "three entries of a line's four"
        );
        arrivals.took(1);
        assert_eq!(hinted(&arrivals), [1, 2, 3, 4]);
        arrivals.took(501);
        assert_eq!(hinted(&arrivals), [126, 127, 0, 1], "entry 505 of 512");
        arrivals.took(7);
        assert_eq!(hinted(&arrivals), [0, 1, 2, 3], "a whole lap");
        assert_eq!(ENTRY * usize::from(DEPTH) / LINE, 128);
    }

    #[test]
    fn a_ring_that_was_not_found_or_wraps_at_no_power_of_two_gets_no_hint() {
        assert_eq!(hinted(&Arrivals::UNKNOWN), [0; 0]);
        assert_eq!(hinted(&Arrivals::at(std::ptr::null(), DEPTH)), [0; 0]);
        let ring = std::ptr::without_provenance(RING);
        assert_eq!(hinted(&Arrivals::at(ring, DEPTH - 1)), [0; 0]);
    }
}
