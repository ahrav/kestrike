//! [`Held`] reuses the backing clock's latest reading while the processor's wrapping count delta stays below
//! the horizon, the processor's guard stands, and the last rate check passed.
//!
//! - HELD-ORDER: every reading is the backing clock's latest, so a reading above an earlier one follows a
//!   backing reading taken between the two.
//! - HELD-WITHIN: `Held` measures the wrapping delta from the processor count it takes before the backing
//!   reading. A delta at or above the horizon ends reuse, as does a fallen guard or a failed rate check.
//! - HELD-GROUND: [`Processor::marked`] guards a reuse against time that the backing clock gains while the
//!   count stands or starts anew. When the processor cannot verify the guard, `marked` returns `false` and
//!   `Held` reads the backing clock.
//! - HELD-CHARGE: a reading stands at most [`Held::charge`] below its instant and never above it. The charge
//!   budgets for elapsed time during reuse and microsecond truncation, and its elapsed-time allowance
//!   assumes the rate bound holds throughout reuse. [`Held::serves`] returns a span less the charge, for a
//!   span that admits, and [`Held::waits`] a span plus the charge, for a span that a party waits out.
//! - CLEAR-READS-BACKING: `clear_suspend` forces the next reading to come from the backing clock.

use std::cell::Cell;

use super::authority::ServingClock;

pub(crate) trait Processor {
    fn count(&self) -> u64;
    /// The stated counts of one second, zero when the processor states none.
    fn rate(&self) -> u64;
    /// Arms the guard ahead of a backing reading.
    fn mark(&self);
    /// `true` while the guard armed by the last `mark` stands; `false` for a processor that cannot verify one.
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
        // If the guard falls between `mark` and the backing reading, the next `now_us` reads the backing clock again.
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

    /// The microseconds a reading can stand below its instant. A reading never stands above its instant.
    pub(crate) fn charge(&self) -> u64 {
        self.charge
    }

    /// The span to admit under on this clock so that every admission falls inside `window` on the backing
    /// clock: `window` less the charge. `None` where the charge leaves no span.
    pub(crate) fn serves(&self, window: u64) -> Option<u64> {
        window.checked_sub(self.charge).filter(|span| *span > 0)
    }

    /// The span to wait out on this clock so that the backing clock shows at least `window`: `window` and the
    /// charge, since the difference of two readings can stand the charge above the backing clock's.
    pub(crate) fn waits(&self, window: u64) -> Option<u64> {
        window.checked_add(self.charge)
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
pub(crate) use thread::{Ground, Thread, ground};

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

    /// The head of the kernel's `struct rseq`, the thread's restartable-sequence area.
    #[repr(C)]
    struct Area {
        cpu_id_start: u32,
        /// Negative as an `i32` while the thread holds no registration of the area.
        cpu_id: u32,
        /// The section pointer.
        section: u64,
    }

    /// The file in which the kernel names the source it computes its clocks from.
    const SOURCE: &str = "/sys/devices/system/clocksource/clocksource0/current_clocksource";
    /// The file in which the kernel lists the sleep states it can enter.
    const SLEEPS: &str = "/sys/power/state";
    /// The blocking calls across which the mark must fall before a thread reuses a reading under it.
    const PROBES: u32 = 3;

    /// What guards a thread's reuse against sleep that the boot clock gains while the count stands or
    /// starts anew.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Ground {
        /// The kernel names another clock source, or its statement could not be read: nothing is reused.
        Absent,
        /// The kernel computes its clocks from the virtual count and lists no sleep state, so its boot
        /// clock gains only what the count gains.
        Sleepless,
        /// The kernel computes its clocks from the virtual count and can sleep: a reuse also needs the
        /// mark, which the kernel clears when it switches the thread out.
        Mark,
    }

    /// The ground the kernel's two statements give: `source` holds the clock-source file and `sleeps` the
    /// sleep-state file, each `None` where the file could not be read. An unread sleep-state file counts
    /// as a kernel that can sleep.
    pub(crate) fn ground(source: Option<&str>, sleeps: Option<&str>) -> Ground {
        if source != Some("arch_sys_counter\n") {
            Ground::Absent
        } else if sleeps == Some("") {
            Ground::Sleepless
        } else {
            Ground::Mark
        }
    }

    /// Blocks the calling thread in the kernel, which switches it out, and returns whether the call
    /// ran its full wait.
    fn block() -> bool {
        let wait = libc::timespec {
            tv_sec: 0,
            tv_nsec: 1_000,
        };
        // SAFETY: `wait` is a live `timespec`, and a null second argument asks for no remainder.
        unsafe { libc::nanosleep(&raw const wait, core::ptr::null_mut()) == 0 }
    }

    /// The calling thread's area, where the C library exports one that holds the head.
    fn area() -> Option<NonNull<Area>> {
        // SAFETY: each name is NUL-terminated, and `dlsym` returns null or the address of an object the
        // C library keeps for the process's life.
        let (offset, size) = unsafe {
            (
                libc::dlsym(libc::RTLD_DEFAULT, c"__rseq_offset".as_ptr()).cast::<isize>(),
                libc::dlsym(libc::RTLD_DEFAULT, c"__rseq_size".as_ptr()).cast::<u32>(),
            )
        };
        if offset.is_null() || size.is_null() {
            return None;
        }
        // SAFETY: both pointers are non-null and name the C library's `ptrdiff_t` and `unsigned int`.
        let (offset, size) = unsafe { (*offset, *size) };
        let thread: usize;
        // SAFETY: the instruction reads the thread pointer into a general register.
        unsafe {
            asm!("mrs {thread}, tpidr_el0", thread = out(reg) thread, options(nomem, nostack, preserves_flags));
        }
        // The area starts `__rseq_offset` from the thread pointer, and its head ends at byte 16.
        NonNull::new(thread.wrapping_add_signed(offset) as *mut Area).filter(|_| size >= 16)
    }

    /// The calling thread's virtual count, with the ground that guards a reuse on it.
    pub(crate) struct Thread {
        /// [`Ground::Mark`] only where the mark fell across every probe.
        ground: Ground,
        /// The thread's area under [`Ground::Mark`].
        area: Option<NonNull<Area>>,
        /// A zero-length section contains no instruction, so a kernel that handles a switch-out of the
        /// thread clears a pointer to it and restarts nothing. Each value owns one, so a mark another
        /// value set on the same thread compares unequal.
        section: Box<Section>,
    }

    impl Thread {
        /// A thread on the ground that the kernel's clock-source and sleep-state files give.
        pub(crate) fn new() -> Self {
            let read = |path| std::fs::read_to_string(path).ok();
            let ground = ground(read(SOURCE).as_deref(), read(SLEEPS).as_deref());
            Self::on(ground, block)
        }

        /// A thread on `ground`. `block` blocks the calling thread in the kernel and returns whether it
        /// did. Retaining [`Ground::Mark`] requires `area` to be `Some` and the mark to fall across each of
        /// [`PROBES`] calls of `block`.
        pub(crate) fn on(ground: Ground, block: impl Fn() -> bool) -> Self {
            let section = Box::new(Section {
                version: 0,
                flags: 0,
                start: &raw const SIGNED.after,
                post_commit_offset: 0,
                abort: &raw const SIGNED.after,
            });
            let mut thread = Self {
                ground,
                area: None,
                section,
            };
            if ground == Ground::Mark {
                thread.area = area();
                let falls = thread.area.is_some()
                    && (0..PROBES).all(|_| {
                        thread.mark();
                        block() && !thread.pointed()
                    });
                if !falls {
                    thread.release();
                    thread.ground = Ground::Absent;
                }
            }
            thread
        }

        fn own(&self) -> u64 {
            core::ptr::from_ref::<Section>(&self.section).addr() as u64
        }

        /// Whether the thread holds a registration of its area.
        fn registered(&self) -> bool {
            self.area.is_some_and(|area| {
                // SAFETY: `area` names the area of the thread that built this value, which lives as long
                // as that thread, and `Thread` is not `Send`, so that thread makes the read. The kernel
                // writes the field between two instructions of this thread.
                let cpu = unsafe { (&raw const (*area.as_ptr()).cpu_id).read_volatile() };
                cpu.cast_signed() >= 0
            })
        }

        /// Whether the area's section pointer names this value's section.
        fn pointed(&self) -> bool {
            self.area.is_some_and(|area| {
                // SAFETY: as for `registered`.
                unsafe { (&raw const (*area.as_ptr()).section).read_volatile() == self.own() }
            })
        }

        /// Clears a section pointer that names this value's section.
        fn release(&self) {
            if let Some(area) = self.area.filter(|_| self.pointed()) {
                // SAFETY: as for `registered`, for a write.
                unsafe { (&raw mut (*area.as_ptr()).section).write_volatile(0) };
            }
        }
    }

    impl Processor for Thread {
        fn count(&self) -> u64 {
            let count: u64;
            // SAFETY: `isb` and the read of the virtual count into a general register change no flag
            // and use no stack.
            unsafe {
                // `isb` completes every earlier instruction ahead of the read, so the processor takes
                // the count no earlier than this call.
                asm!("isb", "mrs {count}, cntvct_el0", count = out(reg) count, options(nostack, preserves_flags));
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
            if let Some(area) = self.area.filter(|_| self.ground == Ground::Mark) {
                // SAFETY: as for `registered`, for a write. The section the kernel then reads lives
                // until `release` clears the pointer.
                unsafe { (&raw mut (*area.as_ptr()).section).write_volatile(self.own()) };
            }
        }

        fn marked(&self) -> bool {
            match self.ground {
                Ground::Absent => false,
                Ground::Sleepless => true,
                Ground::Mark => self.registered() && self.pointed(),
            }
        }
    }

    impl Drop for Thread {
        fn drop(&mut self) {
            // The section is freed after this call, so the area must no longer name it.
            self.release();
        }
    }
}
