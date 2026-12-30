//! Every part but the last spans one stride: the least length at or above `1 / count` of the payload that is an odd number of steps past whole periods, where a period is 2 GiB of device addresses and a step is `1 / count` of a period. The first units of the `count` parts therefore stand at `count` different steps of the period, and parts of one length take new records at one pace.
//!
//! Part `b >= 1` starts at `b * stride - shift`, where `shift` is the device address of the payload's first unit modulo one step, so the device address of each such start is a whole number of steps. Part 0 starts at payload unit 0 and is `shift` units shorter. The last part holds the remaining units: more than one period, and fewer than `count + shift` units more than a stride.
//!
//! `count` is [`PARTS`], eight, where the configuration asks for it and an eighth of the payload holds three periods. A smaller payload takes one part.
//!
//! The entry on the payload's parts under "Payload extents" in `docs/DECISIONS.md` gives the reason for the period and its measurements.

use super::super::device::IO_UNIT;

/// A payload takes one part or `PARTS` parts.
pub(crate) const PARTS: u64 = 8;

/// Units of one period of device addresses, 2 GiB.
pub(crate) const PERIOD_UNITS: u64 = (2 << 30) / IO_UNIT as u64;

pub(crate) const GROUP_UNITS: u64 = 32;

pub(super) const GROUP_RUN: usize = 8;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(transparent)]
pub(super) struct Group(u64);

impl Group {
    const LEFT_BITS: u32 = 6;

    /// Set on a best-fit volume of one part whose records of at most [`GROUP_RUN`] units take their units in groups. A unit lies below `2^40`, so a group's next unit never reaches the bit, and [`open`](Self::open) and [`taken`](Self::taken) keep it.
    const ONE_PART: u64 = 1 << 63;

    /// No open group, on a volume of one part that places in groups.
    pub(super) fn one_part() -> Self {
        Self(Self::ONE_PART)
    }

    /// Whether the volume is one of one part that places in groups.
    pub(super) fn groups(self) -> bool {
        self.0 & Self::ONE_PART != 0
    }

    /// The group that a record of `n` units at `start` opens, `n` at most [`GROUP_RUN`]: [`GROUP_UNITS`] units from `start`, or those up to `part_end`, less the record's.
    pub(super) fn open(self, start: u64, n: u64, part_end: u64) -> Self {
        let opened = Self::of(start + n, GROUP_UNITS.min(part_end - start) - n);
        Self(opened.0 | self.0 & Self::ONE_PART)
    }

    fn of(next: u64, left: u64) -> Self {
        const _: () = assert!(GROUP_UNITS <= 1 << Group::LEFT_BITS);
        Self(next << Self::LEFT_BITS | left)
    }

    /// The group's next unit, while the group holds `n` units more.
    pub(super) fn next(self, n: u64) -> Option<u64> {
        let left = self.0 & ((1 << Self::LEFT_BITS) - 1);
        (left >= n).then_some((self.0 & !Self::ONE_PART) >> Self::LEFT_BITS)
    }

    /// The group behind a record of `n` units at its next unit, which [`next`](Self::next) gave for `n`.
    pub(super) fn taken(self, n: u64) -> Self {
        Self(self.0 + (n << Self::LEFT_BITS) - n)
    }
}

/// The part count of a payload of `payload_units` units whose configuration asks for `asked` parts: [`PARTS`] where `asked` is at least that and an eighth of the payload holds three periods, else 1.
pub(crate) fn part_count(payload_units: u64, asked: u64) -> u64 {
    if asked >= PARTS && payload_units / PARTS >= 3 * PERIOD_UNITS {
        PARTS
    } else {
        1
    }
}

/// The stride of a payload of `payload_units` units in `count` parts, a count from [`part_count`] above 1.
#[inline(always)]
fn part_stride(payload_units: u64, count: u64) -> u64 {
    let step = PERIOD_UNITS / count;
    let share = payload_units / count;
    share + (3 * step - share % (2 * step)) % (2 * step)
}

/// The first unit of part `part` of the `count` parts of a payload of `payload_units` units whose first unit is device unit `offset_units`. `count` comes from [`part_count`].
pub(crate) fn part_begin(payload_units: u64, offset_units: u64, count: u64, part: u64) -> u64 {
    if part == 0 {
        return 0;
    }
    let shift = offset_units % (PERIOD_UNITS / count);
    part * part_stride(payload_units, count) - shift
}

/// `offset_units` locates the payload's first unit on the device. `half` returns 0 when payload unit `unit` falls in the lower half of the device-address period and 1 when it falls in the upper half.
#[inline(always)]
pub(crate) fn half(offset_units: u64, unit: u64) -> usize {
    usize::from((offset_units + unit) % PERIOD_UNITS >= PERIOD_UNITS / 2)
}

/// The number of the part that holds a unit of the payload in `count` parts from [`part_count`] above 1, under the rule of [`part_begin`], as a function of the unit that holds the stride.
#[inline(always)]
pub(crate) fn part_index(
    payload_units: u64,
    offset_units: u64,
    count: u64,
) -> impl Fn(u64) -> usize + use<> {
    let shift = offset_units % (PERIOD_UNITS / count);
    let stride = part_stride(payload_units, count);
    move |unit| ((unit + shift) / stride).min(count - 1) as usize
}

/// The half-open unit range of the part that holds `unit`, a unit of the payload, under the rule of [`part_begin`].
#[inline(always)]
pub(crate) fn part_around(
    payload_units: u64,
    offset_units: u64,
    count: u64,
    unit: u64,
) -> (u64, u64) {
    if count == 1 {
        return (0, payload_units);
    }
    let part = part_index(payload_units, offset_units, count)(unit) as u64;
    part_range(payload_units, offset_units, count)(part)
}

/// For `part < count`, the returned closure gives the part's half-open unit range `(begin, end)`.
#[inline(always)]
pub(crate) fn part_range(
    payload_units: u64,
    offset_units: u64,
    count: u64,
) -> impl Fn(u64) -> (u64, u64) + use<> {
    let shift = offset_units % (PERIOD_UNITS / count);
    let stride = part_stride(payload_units, count);
    move |part| {
        let begin = (part * stride).saturating_sub(shift);
        let end = if part + 1 == count {
            payload_units
        } else {
            (part + 1) * stride - shift
        };
        (begin, end)
    }
}

/// The segments `(start, end)` of the payload units `low..high` in address order, one for each part that holds units of the range: a segment ends at its part's end or at `high`.
pub(crate) fn segments(
    payload_units: u64,
    offset_units: u64,
    count: u64,
    (low, high): (u64, u64),
) -> impl Iterator<Item = (u64, u64)> {
    let mut at = low;
    std::iter::from_fn(move || {
        (at < high).then(|| {
            let end = high.min(part_around(payload_units, offset_units, count, at).1);
            // The walk steps to `end`, so it ends because each part holds its unit.
            assert!(at < end, "the part of unit {at} ends at unit {end}");
            (std::mem::replace(&mut at, end), end)
        })
    })
}
