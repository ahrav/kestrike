# 2027-01-01. The judge of a late Report takes two readings for a delivery, and a failed pick ends no cut

The judge of the gated owner's serving window (`judged` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/gated/held.rs`)
calls a Report late, or in time, by two readings alone: one behind its
submit and one behind its push to the owner. An admission passes only
where a Report can cover it, wherever it stands in the history. A Report
in time covers from its push to the window's length behind its submission.

- A Report that the wrapper planned to hold and never handed on is no late
  Report. It gives a finding.
- A Report that the owner received with one of the two times unread is
  neither late nor in time, and gives a finding. The other readings of the
  record bound what it can have covered: it was submitted ahead of each
  reading of its own line and of each line behind it, and it was pushed
  behind its own readings, or else behind the last submission read ahead of
  it. A window ends at the latest its length behind the submission. Where
  the earliest push lies more than the deadline behind the latest
  submission, the Report gave no window, and the finding says that it cannot
  have come in time.
- A history of one late Report asks for the one that the plan chose.
- An answer whose bytes fail their check is no refusal. It gives a finding
  in a closed window as well.

On an otherwise judgeable history, a run whose one finding is an unread time
that its bounds leave open shows no single hit that no Report covers, and is
run again. Two hits can still ask one Report for times that exclude each
other, so look for that first. An unread time that cannot have been in time is
looked into, as every other finding is.

Reason: the judge took a release that the plan gave a Report for its late
delivery, so a history whose owner received every Report in time passed.
It looked for an admission behind one computed end, counted from the last
Report that was submitted ahead of the first late one. A Report that never
came moved that end, and a later Report hid a hit in the gap ahead of it.

The wrapper that holds Reports (`Late` of `gated/late.rs`) reads the clock
behind the driver's pick and behind the last push of its own. It used one
reading ahead of both, so a Report that came while the thread was off its
processor read shorter than it was. A Report's line stands ahead of the
reading of its submission, so a clock that unwinds there moves the plan to
no other Report.

The ring of a cut (`gated/cut/ring.rs`) enters a poll in which the driver's
pick unwound and counts it as no full poll: neither the kill nor the word to
the successor comes from it. The cut of a failed pick read as a whole one.
Below the full load such a poll is noted as every other one is: the stretch
that the word waits for begins again where the next full poll comes more than
80 us behind the first of them. An accepted write list is one open command of
the ring; it was none, so a full table with a list in it read below the full
load.

The returned owner's record (`gated/returned.rs`) states a Report whose
time is unread as ended, with its status. It files the raw bytes of a Report
in the first place alone, where that one ended in success. Where a write is
recorded and the boot time is the unread one, it fails on the order of the
two. Without a write no order is judged, and the missing write fails. A
command that did not succeed, `unsent` among them, fails separately. It
stated such a Report as pending. Its reader takes the status `unsent`, which
its writer states for a command that the driver took in part.

Limits of the late judge:

- The pickup of a Report is dated behind the driver's pick, so it can read
  later than the device's end. It calls no Report late or in time. It bounds
  what a Report at an unread time can have covered.
- The push is dated behind the pick's last push. A thread that is off its
  processor between the two reads the delivery later than it was.
- The submission is dated behind the driver's take, so a window reads
  longer by that time.
- A Report that the plan chose and whose submission is unread has no
  release. Where it never comes, no finding names it.
- An answer of `error` shows that the owner gave no acknowledgment, and no
  more. It counts as a refusal.
- A refusal is held against the stretch from the computed end to the first
  return alone. One in another gap gives a finding, also where no Report
  covered it.
- The return can come ahead of the last late push, so an admission behind it
  shows no service behind that push. Two readings that are equal at the
  return count as ahead of it. An answer in the microsecond in which the
  window closes counts as ahead of the close, so a refusal there gives a
  finding where it can have been right.
- The cases run a history again only where a run did not take its shape, a
  recorded gap between two dated picks exceeds half the deadline, and runs are
  left. A pick whose time was not read can lie in such a gap. They throw away
  what that run found. That is none of the runs again
  that a person makes behind an unread time.

The ring's form does not say of an entry that its pick unwound. The
returned owner's record states the Report's instant twice, and its judge
does not compare the two.
