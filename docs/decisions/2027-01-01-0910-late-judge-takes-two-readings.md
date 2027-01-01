# 2027-01-01. The judge of a late Report takes two readings for a delivery, and a failed pick ends no cut

The judge of the gated owner's serving window (`judged` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/gated/held.rs`)
calls a Report late, or in time, by two readings alone: one behind its
submit and one behind its push to the owner. The window counts from the
submission of the last Report that they show in time ahead of the first
late one.

- A Report that the wrapper planned to hold and never handed on is no late
  Report. It gives a finding.
- A Report that the owner received with one of the two times unread is
  neither late nor in time. From the Report the window counts from on, each
  such one gives a finding, since it can have given the owner a later
  window. A run with that finding shows nothing and is run again.

Reason: the judge took a release that the plan gave a Report for its late
delivery, so a history whose owner received every Report in time passed.
It counted the window from the last Report that was submitted at all, so a
Report that never came moved the computed end behind an admission that
should have been found.

The wrapper that holds Reports (`Late` of `gated/late.rs`) reads the clock
behind the driver's pick and behind the last push of its own. It used one
reading ahead of both, so a Report that came while the thread was off its
processor read shorter than it was. A Report's line stands ahead of the
reading of its submission, so a clock that unwinds there moves the plan to
no other Report.

The ring of a cut (`gated/cut/ring.rs`) enters a poll in which the driver's
pick unwound and counts it as no full poll: neither the kill nor the word to
the successor comes from it. The cut of a failed pick read as a whole one.
An accepted write list is one open command of the ring; it was none, so a
full table with a list in it read below the full load.

The returned owner's record (`gated/returned.rs`) states a Report whose
time is unread as ended, with its status and its bytes, and fails on the
order of its instants. It stated such a Report as pending.

Limits: a pick that is off its processor between the driver's take of a
completion and the reading behind it states a later time than the device's.
The judge then reads the Report later than it was. The ring's form does not
say of an entry that its pick unwound.
