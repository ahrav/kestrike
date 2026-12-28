//! Part 0 starts at payload unit 0. For `count` parts, `turn` is the step nearest the device-address phase of unit 0. Each later part `b` starts at phase `((turn + b) % count) * step` within the 2 GiB period.
//!
//! Each begin is the lowest unit at or after `b / count` of the payload whose device address has that phase, so a part differs from `1 / count` of the payload by less than one period. `count` is the largest of 64, 32, 16 and 8, at most the configured count, for which `1 / count` of the payload holds two periods; each part is then longer than one period. A smaller payload takes one part.
//!
//! The entry on the payload's parts under "Payload extents" in `docs/DECISIONS.md` gives the reason for the period and its measurements.

use super::super::device::IO_UNIT;

pub(crate) const PARTS_LIMIT: u64 = 64;

/// A payload takes one part or at least `PARTS_LEAST` parts.
pub(crate) const PARTS_LEAST: u64 = 8;

/// Units of one period of device addresses, 2 GiB.
pub(crate) const PERIOD_UNITS: u64 = (2 << 30) / IO_UNIT as u64;

/// The part count of a payload of `payload_units` units. `asked` is 1 or a power of two from [`PARTS_LEAST`] to [`PARTS_LIMIT`], as validation admits.
pub(crate) fn part_count(payload_units: u64, asked: u64) -> u64 {
    let mut count = asked.min(PARTS_LIMIT);
    while count >= PARTS_LEAST && payload_units / count < 2 * PERIOD_UNITS {
        count /= 2;
    }
    if count < PARTS_LEAST { 1 } else { count }
}

/// The first unit of part `part` of the `count` parts of a payload of `payload_units` units whose first unit is device unit `offset_units`. `count` comes from [`part_count`].
#[inline(always)]
pub(crate) fn part_begin(payload_units: u64, offset_units: u64, count: u64, part: u64) -> u64 {
    if part == 0 {
        return 0;
    }
    let step = PERIOD_UNITS / count;
    let turn = (offset_units % PERIOD_UNITS + step / 2) / step;
    let share = part * payload_units / count;
    let phase = (turn + part) % count * step;
    let ahead = (phase + PERIOD_UNITS - (offset_units + share) % PERIOD_UNITS) % PERIOD_UNITS;
    share + ahead
}

/// The half-open unit range of the part that holds `unit`, under the rule of [`part_begin`].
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
    let begin = |part| part_begin(payload_units, offset_units, count, part);
    // A begin stands less than one period past its share and a share holds two, so the unit's part is its
    // share's or the one below.
    let mut part = (unit * count / payload_units).min(count - 1);
    if begin(part) > unit {
        part -= 1;
    }
    let end = if part + 1 == count {
        payload_units
    } else {
        begin(part + 1)
    };
    (begin(part), end)
}
