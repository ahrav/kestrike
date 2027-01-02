# 2027-01-02. The cell's own owner keeps the made clock where its run names no word

The fixture owner of an exercise (`cell/commands.rs`, the commands `start`,
`owner`, `fill` and `check`) reads `KESTRIKE_CELL_CLOCK` through
`cell/hosted.rs`. Unset and `scripted` are the made clock, which reports
each reading trusted and under which the owner attaches through its rig
as it did before this decision. `segment` attaches each volume through
`Clocked` over `Clocks`, by the calls a measured run makes, under the
shipped clock's contract. Every other word exits 2 ahead of any act on a
device.

The made clock stays the clock of a run that names no word, and such a
run counts as no restart under the host's own clock.

Reason for the default: a word that is absent has to keep meaning what it
meant. The cycles that ran so far named no word, and the cases over the
simulated device name none. A default of `segment` would turn each of
them into another run: other bytes to the device through another clock
contract, a refusal on each host with no clock daemon, and records that
claim a clock nobody asked for. The measure's own default, which is
`segment` in the head form, is the measure's and is not changed.

Reason for the second half: a made clock decides what comes back. It
trusts itself, so a warm load under it installs every entry whatever the
host's clock would have said, and a lifetime under it ends where the made
reading says. A cycle under it shows an open under a made clock. So each
record says which clock it ran on:

- the owner's open, ready and end records hold `clock`, the object of
  `provider`, `reading` and `reason` that the gated owner's open record
  holds, so one reader takes both owners' records: `segment` with
  `trusted`, `untrusted` or `unread` and the reader's cause, or
  `scripted` with no reading, since a made clock never states
  `trusted`. The open record also holds `load` in the gated record's
  form, `clock_ahead`, the reading ahead of the first write, and `host`,
  the instance and the boot; the end record also holds
  `untrusted_publishes`;
- a reading in a record is one reading that the owner took: of its own
  reader ahead of its first write, behind its open and at the publish of
  a key with a lifetime, or of its volume's report behind a publish. The
  end record states the last one and counts the publishes whose reading
  was not trusted, so a tenure whose clock was doubtful for a time and
  is trusted again at its end still shows the doubt;
- a record with no `clock` member, as an earlier build wrote it, reads as
  the made clock's and never as the host's;
- one clock a directory, as the gated owner holds it: an owner under
  `segment` lodges the mark `cell-clock` ahead of its tenure; a start and
  an owner under `segment` exit 2 over a directory with no mark in which
  an earlier start entered a tenure, and under the made clock over a
  directory that holds the mark; a fill and a check that name another
  clock than the last start's open record states exit 2;
- under `segment` the owner reads the provider once ahead of its first
  write and exits 2, with nothing written, where that reading is not
  trusted;
- `check` under `KESTRIKE_CELL_RESTART=host-clock`, and under
  `KESTRIKE_CELL_EXERCISE=volume-in-service`, gives a pass only where
  each open and each end record of the cycle states the shipped clock
  with a trusted reading and no untrusted publish, the judged open is
  warm, its load
  installed at least the keys the ledger holds alive, and no key was
  written again behind the open. Every other end names the first of
  those that is missing. A check with neither word judges as the cell's
  rules did: behind a warm open under an untrusted reading it writes each
  missing key again and can pass, which is right where a doubtful clock
  is the thing under test.

The start form (`cell/binding_start.rs`) opens the start commit's own
reader, `SegmentV2::open`, with that commit's default segment and marker
device and the head form's scale, read attempts and bracket, and reads
the trust from the start commit's clock report. That reader reads trusted
on x86-64 alone. On every other host the start form's owner under
`segment` ends ahead of its first write with the reader's cause, and
nothing is trusted by the harness's own word. The measure's word table of
the start form still takes `scripted` alone: what a measured run does is
not part of this decision.

One key of a fill can carry a lifetime, `KESTRIKE_CELL_LIFETIME`, under
`segment` alone. The owner reads its own reader at each publish of that
key. Behind a trusted reading it publishes with a deadline counted from
its reading of the monotonic clock, so the stored pair is the product's
own, made from the provider's reading; behind any other reading it
publishes nothing and the fill ends, since a pair made from a reading
nobody vouches for could read as alive behind its end. `fill` records
the end of the key's life by the run's clock, between its two readings
of the provider around the acknowledged fill, and `check` states that
end, its own reading of the provider around its read of the key, on
which side of the end it read, and what it found.

The invariant: no record and no check lets a run whose clock was made
stand for a run under the host's own clock.

What it costs: the fixture owner's three records carry one to four
members more, also under the made clock, so a reader built before this
decision refuses a record written behind it; readers built behind it
take both forms. A `fill` and a `check` read the clock's word and refuse
one outside the three forms, where they read none before, and behind a
fixture owner's open record they hold that record to the directory's
mark, as they did behind a gated owner's alone. The rule of the mark
stands twice, here and in `hardware_tests/gated/clock.rs`, which is
outside this change.

Not shown: no run on a device was part of this decision. The cases run
over the simulated device with scripted readers, and over saved cycles
with a stand-in for the owner. A record shows the readings that were
taken and nothing of the time between them. The check of
`volume-in-service` names the host and the boot of each side and does
not compare them: whether two clocks that read trusted on two boots
agree is the provider's claim, which no case here tests. The commit that
built the old side of `volume-in-service` so far does not take the
head's cell by the recipe's steps, and no build of it ran here; the old
side's record is held by cases over made records.

Rejected:

- `segment` as the owner's default, for the reason above.
- Handing the host's time to the made clock. The made clock would then
  read like the host's while trusting itself, which is the confusion this
  decision ends.
- The clock as a word beside a cause in the owner's records. Two shapes
  under one member name need two readers, and the gated record's object
  says the same.
