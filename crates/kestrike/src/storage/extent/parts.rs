//! Every part but the last spans one stride: the least length at or above `1 / count` of the payload that is an odd number of steps past whole periods, where a period is 2 GiB of device addresses and a step is `1 / count` of a period. The first units of the `count` parts therefore stand at `count` different steps of the period, and parts of one length take new records at one pace.
//!
//! Part `b >= 1` starts at `b * stride - shift`, where `shift` is the device address of the payload's first unit modulo one step, so the device address of each such start is a whole number of steps. Part 0 starts at payload unit 0 and is `shift` units shorter. The last part holds the remaining units: more than one period, and fewer than `count` units more than a stride.
//!
//! `count` is the largest of 64, 32, 16 and 8, at most the configured count, for which `1 / count` of the payload holds three periods. A smaller payload takes one part.
//!
//! The entry on the payload's parts under "Payload extents" in `docs/DECISIONS.md` gives the reason for the period and its measurements.

use super::super::device::IO_UNIT;

pub(crate) const PARTS_LIMIT: u64 = 64;

/// A payload takes one part or at least `PARTS_LEAST` parts.
pub(crate) const PARTS_LEAST: u64 = 8;

/// Units of one period of device addresses, 2 GiB.
pub(crate) const PERIOD_UNITS: u64 = (2 << 30) / IO_UNIT as u64;

/// The part count of a payload of `payload_units` units whose configuration asks for `asked` parts: a power of two from [`PARTS_LEAST`] to [`PARTS_LIMIT`], or 1.
pub(crate) fn part_count(payload_units: u64, asked: u64) -> u64 {
    let asked = asked.clamp(1, PARTS_LIMIT);
    let mut count = 1 << asked.ilog2();
    while count >= PARTS_LEAST && payload_units / count < 3 * PERIOD_UNITS {
        count /= 2;
    }
    if count < PARTS_LEAST { 1 } else { count }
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
    let shift = offset_units % (PERIOD_UNITS / count);
    let stride = part_stride(payload_units, count);
    let part = ((unit + shift) / stride).min(count - 1);
    let begin = (part * stride).saturating_sub(shift);
    let end = if part + 1 == count {
        payload_units
    } else {
        (part + 1) * stride - shift
    };
    (begin, end)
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
