//! [`Held`] reuses the backing clock's latest reading while the processor's wrapping count delta stays below
//! the horizon, the mark remains set, and the last rate check passed.
//!
//! - HELD-ORDER: every reading is the backing clock's latest, so a reading above an earlier one follows a
//!   backing reading taken between the two.
//! - HELD-WITHIN: `Held` measures the wrapping delta from the processor count it takes before the backing
//!   reading. A delta at or above the horizon ends reuse, as does a cleared mark or a failed rate check.
//!   The kernel clears the [`Processor::mark`] mark at the thread's next switch-out, move or signal.
//! - HELD-CHARGE: [`Held::charge`] budgets for elapsed time during reuse and microsecond truncation. The
//!   elapsed-time allowance assumes the rate bound holds throughout reuse. A caller takes the charge off each
//!   upper limit it compares a reading with; a reading used as a stamp is a lower bound of its instant.
//! - CLEAR-READS-BACKING: `clear_suspend` forces the next reading to come from the backing clock.

use std::cell::Cell;

use super::authority::ServingClock;

pub(crate) trait Processor {
    fn count(&self) -> u64;
    /// The stated counts of one second, zero when the processor states none.
    fn rate(&self) -> u64;
    /// Sets the mark that the kernel clears at the thread's next switch-out, move or signal.
    fn mark(&self);
    /// `false` for a processor with no mark.
    fn marked(&self) -> bool;
}

/// Minimum backing-clock microseconds from the base reading to a rate check.
const CHECK_US: u64 = 1_024;

/// `C` is the backing clock, in microseconds.
pub(crate) struct Held<C, P> {
    backing: C,
    processor: P,
    /// Counts of one reuse span; zero reuses nothing.
    horizon: u64,
    charge: u64,
    /// The count taken before the latest backing reading, and that reading.
    held: Cell<Option<(u64, u64)>>,
    /// The count and reading the next rate check measures from.
    base: Cell<Option<(u64, u64)>>,
    /// `false` before the first rate check.
    steady: Cell<bool>,
}

impl<C: ServingClock, P: Processor> ServingClock for Held<C, P> {
    fn now_us(&self) -> Option<u64> {
        let count = self.processor.count();
        if let Some((before, reading)) = self.held.get()
            && count.wrapping_sub(before) < self.horizon
            && self.processor.marked()
        {
            return Some(reading);
        }
        self.held.set(None);
        // A switch-out between the mark and the backing reading clears the mark, forcing the next `now_us` call to read the backing clock again.
        self.processor.mark();
        let reading = self.backing.now_us()?;
        self.check(count, reading);
        if self.steady.get() {
            self.held.set(Some((count, reading)));
        }
        Some(reading)
    }

    fn clear_suspend(&mut self) {
        self.held.set(None);
        self.backing.clear_suspend();
    }
}

impl<C: ServingClock, P: Processor> Held<C, P> {
    /// `horizon_ns` is measured on `processor`'s count at its stated rate.
    pub(crate) fn new(backing: C, processor: P, horizon_ns: u64) -> Self {
        let counts = u128::from(horizon_ns) * u128::from(processor.rate()) / 1_000_000_000;
        // The charge allows nine eighths of `horizon_ns` for elapsed time and up to 999 ns for microsecond truncation.
        let old = u128::from(horizon_ns) * 9 / 8 + 999;
        Self {
            backing,
            processor,
            horizon: u64::try_from(counts).unwrap_or(0),
            charge: u64::try_from(old / 1_000).unwrap_or(u64::MAX),
            held: Cell::new(None),
            base: Cell::new(None),
            steady: Cell::new(false),
        }
    }

    pub(crate) fn charge(&self) -> u64 {
        self.charge
    }

    fn check(&self, count: u64, reading: u64) {
        let Some((from, at)) = self.base.get() else {
            self.base.set(Some((count, reading)));
            return;
        };
        let Some(read) = reading.checked_sub(at).filter(|read| *read >= CHECK_US) else {
            return;
        };
        let counted = u128::from(count.wrapping_sub(from)) * 1_000_000
            / u128::from(self.processor.rate().max(1));
        let read = u128::from(read);
        // The 16-eighth allowance budgets one microsecond of truncation per backing reading.
        self.steady
            .set(read * 8 <= counted * 9 + 16 && counted * 8 <= read * 9 + 16);
        self.base.set(Some((count, reading)));
    }
}

#[cfg(all(target_arch = "aarch64", target_os = "linux", not(miri)))]
pub(crate) use thread::Thread;

#[cfg(all(target_arch = "aarch64", target_os = "linux", not(miri)))]
mod thread {
    use core::arch::asm;
    use core::ptr::NonNull;

    use super::Processor;

    /// The kernel's `struct rseq_cs`.
    #[repr(C, align(32))]
    struct Section {
        version: u32,
        flags: u32,
        start: *const u32,
        post_commit_offset: u64,
        abort: *const u32,
    }

    #[repr(C)]
    struct Signed {
        signature: u32,
        after: u32,
    }

    /// The kernel requires the word before a section's abort address to equal the registration's signature;
    /// the C library registers this value on AArch64.
    static SIGNED: Signed = Signed {
        signature: 0xd428_bc00,
        after: 0,
    };

    /// The calling thread's virtual count, and as its mark the section pointer of the
    /// restartable-sequence area the C library registered for the thread.
    pub(crate) struct Thread {
        /// `None` when the C library exports no registered area.
        area: Option<NonNull<u64>>,
        /// A zero-length section contains no instruction, so the kernel clears a pointer to it at each
        /// switch-out, move and signal of the thread and restarts nothing. Each value owns one, so a mark
        /// another value set on the same thread compares unequal.
        section: Box<Section>,
    }

    impl Thread {
        pub(crate) fn new() -> Self {
            let section = Box::new(Section {
                version: 0,
                flags: 0,
                start: &raw const SIGNED.after,
                post_commit_offset: 0,
                abort: &raw const SIGNED.after,
            });
            // SAFETY: each name is NUL-terminated, and `dlsym` returns null or the address of an object the
            // C library keeps for the process's life.
            let (offset, size) = unsafe {
                (
                    libc::dlsym(libc::RTLD_DEFAULT, c"__rseq_offset".as_ptr()).cast::<isize>(),
                    libc::dlsym(libc::RTLD_DEFAULT, c"__rseq_size".as_ptr()).cast::<u32>(),
                )
            };
            if offset.is_null() || size.is_null() {
                return Self {
                    area: None,
                    section,
                };
            }
            // SAFETY: both pointers are non-null and name the C library's `ptrdiff_t` and `unsigned int`.
            let (offset, size) = unsafe { (*offset, *size) };
            let thread: usize;
            // SAFETY: the instruction reads the thread pointer into a general register.
            unsafe {
                asm!("mrs {thread}, tpidr_el0", thread = out(reg) thread, options(nomem, nostack, preserves_flags));
            }
            // The area starts `__rseq_offset` from the thread pointer and holds its section pointer in bytes 8 to 15.
            let area = thread.wrapping_add_signed(offset).wrapping_add(8) as *mut u64;
            Self {
                area: NonNull::new(area).filter(|_| size >= 16),
                section,
            }
        }

        fn own(&self) -> u64 {
            core::ptr::from_ref::<Section>(&self.section).addr() as u64
        }
    }

    impl Processor for Thread {
        fn count(&self) -> u64 {
            let count: u64;
            // SAFETY: the instruction reads the virtual count into a general register.
            unsafe {
                asm!("mrs {count}, cntvct_el0", count = out(reg) count, options(nomem, nostack, preserves_flags));
            }
            count
        }

        fn rate(&self) -> u64 {
            let rate: u64;
            // SAFETY: the instruction reads the count's frequency into a general register.
            unsafe {
                asm!("mrs {rate}, cntfrq_el0", rate = out(reg) rate, options(nomem, nostack, preserves_flags));
            }
            rate
        }

        fn mark(&self) {
            if let Some(area) = self.area {
                // SAFETY: `area` names a field of the area of the thread that built this value, which lives
                // as long as that thread, and `Thread` is not `Send`, so that thread makes the write. The
                // section the kernel then reads lives until `drop` clears the pointer.
                unsafe { area.write_volatile(self.own()) };
            }
        }

        fn marked(&self) -> bool {
            self.area.is_some_and(|area| {
                // SAFETY: as for `mark`; the kernel writes the field between two instructions of this thread.
                unsafe { area.read_volatile() == self.own() }
            })
        }
    }

    impl Drop for Thread {
        fn drop(&mut self) {
            if let Some(area) = self.area.filter(|_| self.marked()) {
                // SAFETY: as for `mark`. The pointer names this value's section, which is freed after this write.
                unsafe { area.write_volatile(0) };
            }
        }
    }
}
