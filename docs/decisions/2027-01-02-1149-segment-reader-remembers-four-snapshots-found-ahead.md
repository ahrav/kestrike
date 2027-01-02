# 2027-01-02. The segment reader trusts no snapshot that one of its readings found ahead of the clock, however many were found behind it

`Reader` of `crates/kestrike/src/storage/portable/segment_v2.rs` keeps the
generation and body of up to four distinct snapshots that a reading found
ahead of the clock, where it kept one: the field `ahead`, of `AHEAD_PAIRS`
places. A pair that it keeps takes no second place when a reading finds it
ahead again. Where each place holds a pair and a further distinct pair is
found ahead, the pair kept longest leaves, and the reader keeps the lowest
and the highest `as_of` of every pair that left, in the field `left`.
`Reader::attempt` alone sets both fields.
`Reader::verdict` passes no snapshot whose generation and body `ahead` holds,
and none whose `as_of` lies from the lowest to the highest of `left`, both
included. Such a reading reads `Suspended` once a bracket has shown a suspend
and `NoWriterUpdate` otherwise, where every earlier check passes, as the one
remembered pair read. The order of the checks stands, and each reading that
was refused keeps its cause.

This ends one limit of the entry of [Decisions](../DECISIONS.md) of 2026-12-28
that opens "The segment reader does not trust the last snapshot that a reading
found ahead of the clock": "the reader keeps one pair, and a snapshot found
ahead and then displaced by a later one found ahead is judged by its `as_of`
alone if it returns". The entry stays as written, and its other sentences
hold: no floor is set on `as_of`, the memory stands on the reader and outside
the bracket chain, and its other limits stand.

Reason: the entry's own ground holds for a displaced snapshot as for the last
one. The daemon stamps `as_of` on the coarse monotonic clock, which never
leads the reader's fine one, so an `as_of` ahead of a sample taken behind the
body's reads dates no write. With the floor set, two snapshots read ahead of
the clock and the first one's bytes in the segment again, by a daemon that
restarted or a file that was put back, read trusted once the clock had passed
the first `as_of`, over bytes that show no update since the reader's floor.

What the entry promises of a publication that differs stays whole while four
or fewer distinct snapshots were found ahead: a snapshot that differs from
each remembered pair in its generation or in one field of its body is judged
by its own `as_of` against the reader's floor, also one dated below a
remembered `as_of`. The one state in which a publication that differs is
refused: once a pair has left, a snapshot dated from the lowest to the
highest `as_of` of the pairs that left is refused for as long as its date
lies inside, since the reader cannot tell it from one of them. The reader keeps two instants and not the highest alone: with the
highest alone, one pair that left, dated days ahead, would refuse each right
publication until the clock reached its date.

Prices and limits. Nothing narrows the two instants in a reader's life. For a
daemon that writes, the state ends by itself: each new publication is dated
by the running clock, and once the clock has passed the higher instant none
is dated inside. The one reader that the state can hold for long is a reader
from which two pairs left whose dates lie far apart, one dated near the
clock and one dated days ahead, say by a file that was put back: it refuses
each publication until the clock has passed the later date, or until the
owner's next start builds a new reader. A new
reader holds no pair and no instants: its floor refuses a snapshot dated
before it, and a snapshot dated ahead of that floor that no reading of the new
reader reads while it is ahead is judged by its `as_of` alone, which is the
entry's limit on a snapshot that lay ahead of the clock when the reader set
its floor. An attempt that yields no body, one longer than one second among
them, still reads no snapshot. A restarted daemon that publishes a remembered
generation with every field of its remembered body is still not told from the
refused bytes. No reading takes a further read of the segment, of a clock or
of the marker device, and none allocates: a reading compares its snapshot
with four pairs and two instants. A reader is 192 bytes larger, 632 where it
was 440, and an attach charges its clock provider by its size
(`ProviderShape::bytes`) against the start's allowance, so an attach over the
segment clock is charged that much more. The allowance is the plan's bound
on a warm start's charges and 1,073,741,824 bytes at the least (`BUDGET` of
`crates/kestrike/src/host/plan.rs`); the budget of `engine_bytes`, which the
plan judges the storage's own charge against, holds no byte of the reader.

The cases, each on a host with no recorded writer and on one that admits its
writer, in `segment_v2_tests.rs`:
`a_snapshot_found_ahead_of_the_clock_is_trusted_by_no_reading_behind_a_later_one_found_ahead`,
`each_of_four_snapshots_found_ahead_of_the_clock_is_refused_when_it_returns`,
`a_snapshot_dated_in_the_span_of_those_that_left_the_four_is_refused_and_one_beside_it_trusted`,
`a_publication_dated_below_a_remembered_as_of_is_trusted_while_each_pair_is_held_whole`
and
`a_snapshot_found_ahead_of_the_clock_again_takes_no_second_place_among_the_four`.
The module text of `segment_v2.rs`, the comment of `Untrusted::NoWriterUpdate`
in `crates/kestrike/src/storage/portable/clock.rs` and check 12.2 of
`docs/runbooks/failover/RB-activation.md` say the same.
