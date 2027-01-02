# 2027-01-01. On `nvme` a pass's walk rests by the journal's room, and a pressed pass goes at 1,066 MB a second

**What this gives up.** Where the former rule gave a pass's walk no rest, the walk can
rest now, and its image then stands later by the time of that rest, which over a large
table is seconds. The reckoning that allows the rest takes the last measured pass for
the time behind the walk, with each unit at the former pressed pace or slower. Where the
units of the very pass that it allowed a rest take over a quarter longer than that, or
the journal quickens behind a rest,
the journal can fill ahead of the image. Uploads then wait for the pass's end, in a
pass that the former rule would have ended in time. A walk does not rest in an idle
thread, so a load that grows where the thread has air finds the walk over or well
along. Two histories stay in which the rest was spent: the thread is nearly full and
the same uploads come to take twice the blocks inside the walk, as where each evicts
two objects in place of one; and hits or probes fill every turn up to the instant at
which the uploads double. What is kept back makes that rarer
and does not rule it out. The next pass counts the new time. A pass also lasts longer
while the journal has room, so the least room that a pass leaves is smaller over a
small table.

A capture pass walks every slot of the table on the owner's thread. On a local
drive one turn of that walk visits up to 410 slots, so its rest decides how much of
the thread it takes. It took a twentieth, and the whole rest went once the blocks
left to the journal's capacity were the margin and half of what the pass lets in.
Over a large table that mark was behind the owner at a pass's first turn. The walk
then took more of the thread than uploads near the owner's full rate leave free,
and small uploads queued in each pass.

On `nvme` the walk now aims at the share of the thread that the journal's room asks
for, from a twentieth up to a half (`Duties::rests_by_room` and `WalkRoom` in
`crates/kestrike/src/host/duties_capture.rs`). It reckons how long the blocks left
last, takes off the time of the pass behind the walk, and spreads the walk over what
is left. `AttachShape::walks_by_room` names the kinds. `ebs` and `hdd` rest and pace
their passes as before: no gain was shown there, and a device that slows behind a walk
that rested costs more on them.

**In an idle turn.** A walk that rested while the owner had nothing to do spent time
that it needed once the load doubled. So inside its rest the walk takes a batch of at
most 64 slots on each turn of the owner that received no datagram, sent none and
published no upload (`Owner::took_nothing`, read behind the poll of the same turn).
The batch is booked: the rest's end moves by as many times the batch's time as the
share says (`WalkShare::lends`), so over a busy stretch behind it the walk asks for no
more than its share. An upload that comes into such a batch waits for it, each upload
of the walk's seconds finds a cooler cache, and the walk holds the capture mutex in
more turns, beside which a suffix step tries again. A thread that hits or a peer's
probes fill lends nothing, and no count says so.

On a turn that is due the walk takes all that it is lent there, idle or not. A form
that took 64 slots on those turns too fell behind for good where the walk asked for a
large share and every second turn was idle: the policy's slots a turn end the visit
that should have caught up.

**What a unit counts.** At least 15,360 nanoseconds, the former interval of a pressed
pass, though the units now go out at half of it. A drive whose commands end late, yet
inside the former interval, held no former pass up, and it holds up a pass at twice
that pace. A walk that counted its units at the faster pace had by then rested away the
room that they needed, and the journal filled ahead of an image that the former rule
would have ended in time. Counted at the former interval, no such drive does that
beside an even load. It costs rest: over some tens of millions of objects, near the
owner's full rate, the walk of a pass takes none, as by the former rule, and what such
a pass gains is the copy's price and its faster units. Two commands out at once behind
a walk that ran late were weighed in its place. They keep the rest, and they gain
nothing on a drive that serves one command after the other.

**What it keeps back.** The margin, a sixteenth of half the region, and a quarter of
the time behind the walk. The blocks of the sixteenth are set free in step with the
slots visited, so that the walk holds its share where it comes short on its way.

**Where it does not reckon.** A tenure's first pass, a table over twice the measured
one, a journal that no reading saw rise and a walk that was never timed keep the
former rule. A walk that was given no rest takes none to its end, and each of its
turns is the former one: one visit of the policy's slots with no reading of the
clock. An exit's walk does not wait for a rest. A visit that advanced no slot, as
beside a busy lock, books none. In none of these does an idle turn lend a batch.

**The pressed pace.** The time behind the walk is mostly that of the units. At the
533,333,334 bytes a second of
[the entry of 2026-12-31](2026-12-31-0150-pressed-pass-on-nvme.md) a pass over some
tens of millions of objects outlasts the journal near the owner's full rate. A pressed pass on a local
drive now takes a unit each 7,680 nanoseconds, 1,066,666,668 bytes a second with its
read-backs (`AttachShape::pressed_share`), and each 15,360, the former pace, while
more than a quarter of the region is left and a paced pass would fit in it. A journal
block beside it is charged the part that a unit is charged. That entry's clause of
one unit command at a time stands, and so does the lead by which the journal's room
asks a pass: this pace makes the policy a graded one (`CapturePolicy::graded`), and a
pass whose walk rests by the room takes neither the earlier start nor the second
command of other graded passes. A second command would take one more write place from
the uploads, and a start that waits for half of the region would end a slow pass over
a small one too late. One command at a time does not keep the last place for an upload
in every shape either. Beside a journal write, with payload writes in all other places
but one, a run that is due at this pace and was not at the former takes that place.

**A planned restart.** It is judged by the last pass's whole time, as before, and that
time holds the walk's rest. A restart's own walk takes none, so over a large table a
restart can be held for one pass that it would have outlasted.

What stays: the cut, the side list, the read-back of every unit ahead of the
publication, the proof and the Publish.

Not shown: reads beside a pass at this pace, and a device that slows inside one pass.

The pressed pace's cases, its sentences in the guide and its obligation are another
author's, who wrote them for a faster pace; a program set them to this one.
