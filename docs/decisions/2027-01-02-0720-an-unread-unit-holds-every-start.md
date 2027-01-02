# 2027-01-02. A start that cannot read a unit of its checkpoint holds, however many starts that takes, and no unit is given up

A data unit of the checkpoint that no read returns is unread, and not lost.
The start installs and serves nothing, takes no fill, writes nothing to the
device and leaves the record's checkpoint, cut and ancestry as they are. The
next start reads the unit again. No time, no number of starts and no number of
tries gives the unit up. The code is `SlotReader` in
`crates/kestrike/src/storage/checkpoint.rs`.

**Who does not keep it yet.** A start whose memory does not hold the warm plan
can still drop the checkpoint: it refuses ahead of its first read of the slot,
so nothing that it has read keeps the cold fallback from the clear, whatever an
earlier start left unread there. The guarantees mark it so, and the change that
keeps the checkpoint behind such a refusal takes the mark off. An owner of an
earlier build, a standby or a rollback of it among them, does not keep it
either: it can open without such a data unit and publish another slot, and the
record holds no mark that keeps it out.

**Reason.** A start gave such a unit up once one read of it alone and each of
`metadata_retries` further ones had ended in the NVMe status Unrecovered Read
Error, for at most four units. It opened without the rows on them, and behind
its Publish, which named another slot, no later start read the unit. So
acknowledged objects were gone for good, though the unit could read again and
the objects' own bytes could be whole. Both counts were assumed, and no reading
of a failing disk stood behind either. The durability guarantees had said before
that the next start reads anew, and that sentence holds again.

**What goes.** The class of a lost unit with its count (`LOST_UNITS`), the
further tries of a unit whose own read failed, and the bit of the readiness word
that held hits and fills behind such a load. A further try never helped a start:
a unit that read behind a failed read of it alone stayed unread, so the tries
served the loss alone.

**What stays.** The first read of each unit alone behind a failed command over
several units, at a tenure that runs capture passes and over a slot of two or
more data units, for four windows of a load at the most (`SPLIT_WINDOWS`) and up
to one deadline, 600 s behind the attempt's begin. It lets a start open where a
long command failed for one bad unit and each unit reads alone. The guarantees
say that a failed read is not issued again in the same start, and this read is
their one exception, with these bounds written beside it. The bounds hold down
the reads that one start adds behind failed commands, and both numbers are
assumed. So a start over a fifth such window, and one whose reads alone do not
fit in the deadline, hold, also where each unit would read alone. That is a hold
of that start, by the length of its commands, their failures and their time, and
a later start opens over the same slot only where its reads return every unit.
Damage that two reads agree on keeps its rule, and so do the second read behind
a failed check and the rule that a start in which a slot command failed clears
no checkpoint. Behind a data unit with such damage the load holds every fill
until its first Publish and serves its restored entries, as before.

**What it costs.** A unit that never reads holds its shard at every start, and
the shard serves no hit and takes no fill meanwhile. Each
start that the records admit spends one attempt of the shard record. Behind the
last of a generation a start refuses ahead of its read of the slot, also where
the unit would read again. On a volume of shared reach the owner's restart then
asks for the volume's retirement, which has its own checks and approvals and
shows nothing of the unit. `load-refused` tells a
person at the onset of the refusal and `retention-damage` once for each tenure
that is held so, each from an entry that a sealed report carried. `shard-blocked`
and `shard-unserved` read the zone's status and no entry: they say that the
shard is not served, and not why. No act of
an operator ends such a hold, save the loss of the volume: the fallback clears a
checkpoint for the causes `Saved` and `Limit` alone and with no failed read, and
the reconciler replaces a volume on the control plane's evidence of its loss
alone. An act that gives up one checkpoint by name is a change of its own, and
no program takes one by itself.

**Entries of [Decisions](../DECISIONS.md) that this ends.**

- The one of 2026-12-26 that opens "At a tenure that runs capture passes, a slot
  data unit whose every read": ended whole. The case
  `a_data_unit_no_read_returns_holds_each_start_and_the_start_that_reads_it_serves_the_whole_ledger`
  ended it: under that entry the first of its three starts opens.
- The one of 2026-12-27 that opens "A load loses at most four units": ended
  whole. The case `a_load_holds_for_one_unit_the_device_cannot_read_as_for_many`
  ended it.
- The one of 2026-12-28 that opens "A slot unit is judged by the reads of that
  unit alone": ended where it speaks of a lost unit, of retries and their counts
  of reads, of the replacement hold and of a first damage that names a lost unit
  beside other damage. Its rules on the read of a unit alone, on `failed_reads`,
  on the four windows and on the deadline stand.
- The one of 2026-12-16 that opens "A recovery that meets damage keeps the
  behavior": ended in its sentence on unread data units that "are excepted since
  2026-12-26". Its sentence on a unit that the device leaves unread has no
  exception again.
- The one of 2026-12-29 that opens "Behind a warm load no write of a fill
  leaves": ended where it names a data unit "that the device could not read" and
  the few that a load "may count as lost". It stands for a unit that failed its
  check.
- The one of 2026-12-28 on the alarm row `replacement-refused` stands, with
  another reason: the row pages a tenure that opened cold and, with each slot
  spent, can start no further pass, start behind start, as
  `three_starts_in_a_row_that_can_start_no_pass_each_page_once_behind_reports_that_read_served`
  shows.
- The one of 2026-12-26 on the progress status of a read that ends in
  Unrecovered Read Error stands: several units whose reads fail can together
  pass the restart grace.

**Reports of earlier builds.** An owner of an earlier build can seal an `open`
entry whose load went on without a data unit. The report's codec and the alarm
rows take such an entry as before, and the recovery guide keeps its escalation
for it.
