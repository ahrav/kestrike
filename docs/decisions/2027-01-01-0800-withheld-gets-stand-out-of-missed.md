# 2027-01-01. `entries.missed` leaves out the GETs that an owner ends because it withholds its reads

The entry of 2026-12-28 on schema 12 in [Decisions](../DECISIONS.md) says
that `missed` counts the owner's answers of missing. From this build on it
counts such an answer only where the lookup found no live object or the first
extent named another key. The answer to a GET that the owner ends because it
withholds its reads stands out of the count. Reason: the deploy gate reads
the share of `served` in `served` and `missed` together and sets the tenure
it grades against the tenure ahead of it (`Answered::lost_against` in
`crates/kestrike/src/failover/rollout/gate.rs`). An owner that withholds
can answer missing without having lost the object. So a withhold in the
graded tenure could halt a sound build as `hits-lost`, and a withhold in the tenure ahead
lowered the bar, so that a build that had lost its contents could pass.

(1) The cause is fixed when the GET ends, and it stays with the answer up to
the send call that counts it. A GET turned away at its admission, one parked
behind a fill and one that waits for a read seat are such GETs where the
withhold ended them. An answer to a missed lookup that was queued ahead of a
withhold counts also where it leaves under it. An answer to a GET
that the withhold ended stays out of `entries.missed`, also where it leaves or
is sent again behind the withhold's end; the serve core's count by status
still takes it.

(2) A subtraction at the gate or in the report was the other road. It is not
taken, since a frame can be dropped or sent again between the two counts.

(3) The wire keeps its bytes, and the client still reads `Missing`. The
report keeps schema 16: a production build's first sealed report freezes the
units, and no production build has sealed one.

(4) The gate's rule stays: it halts below half the share of the tenure ahead,
and each side needs 1,000 counted outcomes, which are completed reads and the
missing answers that count, repeats among them. A GET that a withhold ended
adds nothing. So an owner that withholds for most of its first GETs comes to
that count later, or is passed over where another tenure comes to it first. The
entry of 2026-12-29 on the share of hits in Decisions says that an owner that misses
every GET halts by its 1,000th GET. No numbered GET halts. The gate judges on
a tick that reads a report of the graded tenure with at least 1,000 counted
outcomes beside at least 1,000 of the tenure ahead, and it halts where the
share is below half of the earlier one.

Limits: no field states how many GETs were answered under a withhold.
Across the release that carries this change the tenure ahead still counts
the old way, so its share can read lower than the same answers give today.
No program that ships opens a deploy phase.
