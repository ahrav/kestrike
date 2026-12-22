//! Research arm of bet 50 of the outside seat outside-explore-hit-ns; kept on no branch.
//!
//! Counts the frame tags by the width of the computation that made them, and holds the run-time values of the
//! bet's fixture and forms.

use std::cell::Cell;

thread_local! {
    /// Tags computed, by the chains of the computation: index 1 is a tag alone, 2 to 4 a group's.
    pub(crate) static TAGS: [Cell<u64>; 5] = const { [const { Cell::new(0) }; 5] };
    /// The same, summed over the owner's polls alone.
    pub(crate) static OWNER_TAGS: [Cell<u64>; 5] = const { [const { Cell::new(0) }; 5] };
    static FORM: Cell<u64> = const { Cell::new(u64::MAX) };
}

/// One computation of `width` chains made `width` tags.
#[inline(always)]
pub(crate) fn tagged(width: usize) {
    TAGS.with(|tags| tags[width.min(4)].set(tags[width.min(4)].get() + width as u64));
}

/// The counts at this instant.
pub(crate) fn mark() -> [u64; 5] {
    TAGS.with(|tags| std::array::from_fn(|at| tags[at].get()))
}

/// Books the tags since `mark` to the owner.
pub(crate) fn owner_since(mark: [u64; 5]) {
    let now = self::mark();
    OWNER_TAGS.with(|tags| {
        for at in 0..5 {
            tags[at].set(tags[at].get() + (now[at] - mark[at]));
        }
    });
}

/// The owner's counts, zeroed.
pub(crate) fn take_owner() -> [u64; 5] {
    OWNER_TAGS.with(|tags| std::array::from_fn(|at| tags[at].replace(0)))
}

/// The environment's number under `name`, or `default`.
pub(crate) fn number(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(default)
}

/// `FORM50`: a word of switches for the bet's forms. Bit 0: the owner's receive tags its bare frames and lone
/// GETs in groups whatever stands between them.
#[inline]
pub(crate) fn form(bit: u32) -> bool {
    if FORM.get() == u64::MAX {
        FORM.set(number("FORM50", 0));
    }
    FORM.get() >> bit & 1 == 1
}

/// Sets the form's word for the passes that follow.
pub(crate) fn set_form(word: u64) {
    FORM.set(word);
}

thread_local! {
    /// The tags `pretag50` made, by receive slot; every entry is `None` between receives.
    static PRE: [Cell<Option<[u8; 16]>>; 64] = const { [const { Cell::new(None) }; 64] };
}

/// Keeps `tag` for the datagram in receive slot `slot`.
#[inline]
pub(crate) fn pre_set(slot: usize, tag: [u8; 16]) {
    PRE.with(|pre| pre[slot].set(Some(tag)));
}

/// The tag kept for receive slot `slot`, taken.
#[inline]
pub(crate) fn pre_take(slot: usize) -> Option<[u8; 16]> {
    PRE.with(|pre| pre[slot].take())
}

thread_local! {
    /// The descriptors of the counters `open_events` opened, -1 where none.
    static EVENT_FDS: [Cell<i32>; 6] = const { [const { Cell::new(-1) }; 6] };
}

const ENABLE: libc::c_ulong = 0x2400;
const DISABLE: libc::c_ulong = 0x2401;
const RESET: libc::c_ulong = 0x2403;

/// Opens the counters `EVENTS50` names (`KIND:CONFIG`, comma separated, at most six, the configuration in
/// hexadecimal) for this thread's user-mode work, stopped, and returns how many opened.
pub(crate) fn open_events() -> usize {
    let Ok(text) = std::env::var("EVENTS50") else {
        return 0;
    };
    let mut opened = 0;
    for spec in text.split(',').take(6) {
        let (kind, config) = spec.split_once(':').expect("EVENTS50=KIND:CONFIG");
        let kind: u32 = kind.parse().expect("a kind");
        let config = u64::from_str_radix(config.trim_start_matches("0x"), 16).expect("a code");
        // `perf_event_attr` of 112 bytes: type, size, config, and the flag word at byte 40.
        let mut attr = [0u64; 14];
        attr[0] = u64::from(kind) | 112 << 32;
        attr[1] = config;
        // disabled, exclude_kernel, exclude_hv.
        attr[5] = 1 | 1 << 5 | 1 << 6;
        // SAFETY: `attr` is a live attribute block of the size it names, which the call only reads.
        let fd = unsafe { libc::syscall(libc::SYS_perf_event_open, attr.as_ptr(), 0, -1, -1, 0) };
        assert!(fd >= 0, "the kernel opened the counter {spec}");
        EVENT_FDS.with(|fds| fds[opened].set(fd as i32));
        opened += 1;
    }
    opened
}

fn each_event(request: libc::c_ulong) {
    EVENT_FDS.with(|fds| {
        for fd in fds {
            if fd.get() >= 0 {
                // SAFETY: the descriptor is this thread's open counter.
                unsafe { libc::ioctl(fd.get(), request, 0) };
            }
        }
    });
}

/// Starts the open counters.
#[inline]
pub(crate) fn count_from() {
    each_event(ENABLE);
}

/// Stops the open counters.
#[inline]
pub(crate) fn count_to() {
    each_event(DISABLE);
}

/// Reads the open counters and zeroes them; 0 where none is open.
pub(crate) fn take_counts() -> [u64; 6] {
    EVENT_FDS.with(|fds| {
        std::array::from_fn(|at| {
            let fd = fds[at].get();
            if fd < 0 {
                return 0;
            }
            let mut value = 0u64;
            // SAFETY: `value` is eight live writable bytes and `fd` this thread's open counter.
            let got = unsafe { libc::read(fd, (&raw mut value).cast(), 8) };
            assert_eq!(got, 8, "the counter was read");
            // SAFETY: as above.
            unsafe { libc::ioctl(fd, RESET, 0) };
            value
        })
    })
}
