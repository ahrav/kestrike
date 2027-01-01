# 2027-01-01. The bind runbook's hand-back holds each attachment through a verified open, and the vouch ahead of a release runs from the line that ended the bind

Step 1's "Rollback or roll-forward" of
`docs/runbooks/failover/RB-bind-volume.md` hands a stopped service back
under a bar on attachments, and the hand-back ends at a verified open. The
runbook's revision is 192.

This adds to the entry of 2026-12-27 in [Decisions](../DECISIONS.md) that
opens "Step 4 of `docs/runbooks/failover/RB-bind-volume.md` routes every
refusal", and it replaces one sentence of that entry: "The order is one: the
agreements in force and the handoffs vouched, then every block, then the
start, then the report that discharges the agreements." Every other
statement of that entry on the hand-back stands.

**Who holds an attachment.** The operator who hands the service back. From
the start of the first block of a hand-back until the open of the started
service is verified, or the hand-back is given up, nothing is attached to
`{bind_host}` and nothing is detached from it. It is the bar that step 3's
Precondition states for a bind and a release, kept for another span. Where
it cannot be kept for that span, the service stays stopped and the operator
escalates, as for an agreement that cannot be kept.

**The order.** Every agreement is in force and each handoff is vouched; the
bar begins; every block is run; the service is started; its open is
verified; and only then does the operator report the hand-back made to each
operator that agreed, which discharges the agreements.

**The start.** The start is the act of the service's own procedure, under
that procedure's effect. Step 1 stays READ-ONLY: its blocks and its reads
change nothing. The service is started once. Behind a start that fails, or
that has not returned within `{bind_wait}`: no second start, a report to
each operator that agreed that the hand-back is given up, and an escalation.

**How the open is verified.** Inside `{bind_wait}` of the start, for each
volume the service opens, by two prints. The volume's block, run again,
prints the controller, the names and the device numbers that it printed
ahead of the start. Step 2's read, made as that step's Action makes it,
prints two headings that hold the block's device lines and, behind them, a
line that starts `device confirmed: ` and names a process of the started
service on one of those device numbers. Three ends follow:

- Both prints show it: the hand-back is made, and its report discharges the
  agreements.
- A block prints otherwise, or such a line names a process of the service on
  a device number that no block printed ahead of the start: the service is
  stopped again by its own procedure at once, nothing is started, and the
  operator escalates with both prints. Behind that stop's return the
  hand-back is given up and reported so.
- No read inside the wait names a process of the service: the service stays
  as it is, the bar and the agreements stay in force, and the operator
  escalates.

**Why no open changes in code.** Two roads were open: an open that takes
each volume by an identity that an attachment cannot reuse and refuses a
mismatch, or a runbook that says who holds each attachment and how the open
is verified. The second is taken. A service that this rule hands back is
whatever held the namespace open at step 2, of any maker, and the runbook
has no word on how such a service names its device. An open by an identity
in this product's code would cure this product's services alone, and those
open no node of the namespace: the owner of a state directory and a
`kestrike-soak` run attach through a controller on `vfio-pci` by a bind's
record and refuse a controller on `nvme`. So for such a service no read
names a holder, and its hand-back by this rule ends in the third end above.

Reason: the rule kept one order, the agreements, the blocks, the start. A
block shows a volume's controller and its devices for the moment of its
run. The agreements keep the other owners' binds out, and nothing held the
attachment: between a block's return and the service's open a volume could
be detached and its kernel name go to the next attachment, and a service
whose configuration names the first kernel device would open another
volume. The rule's list of failures also named no start that fails or does
not return, so the agreements stayed open behind one.

Limits:

- The hold ends at the verified open. An open that the service makes later
  by a kernel name is under the service's own procedure.
- No program holds the bar. The operator keeps attachment changes off the
  host, as for a bind and a release.
- Step 2's read names a holder by its process and its device number for the
  moment of the read. `scripts/bind-holders.sh` and step 2's fields stand
  as they were. Whose process a line names rests on the two reads that step
  2's Deviation gives for such a line.
- The word row of
  `crates/kestrike-tools/tests/readiness_words/tables/volume-requirement.json`
  holds step 1's "Rollback or roll-forward" whole. It holds the runbook's
  words and nothing of what an operator does with them.
- No run stands behind the rule: the runbook's section "What has been run"
  records 0 hand-backs by step 1's Rollback, and no rehearsal has walked
  the bar or the verified open.

## The vouch ahead of a release

The vouch that step 3's "Rollback or roll-forward" of the same runbook sets
ahead of every release runs over one interval and names what has to stand
unchanged. Step 3's Rollback and step 4's Action state the interval in the
same words.

This replaces the seventh condition of the entry of 2026-12-27 named above,
"Whoever can restore or maintain the state directory vouches that the
directory, its record and the device's assignment stand unreplaced from that
read through the release's return", in its interval and in what it names.
The vouch still stands once, in step 3's Rollback, and each release that
cites the Rollback's conditions takes it by its citation: the release of
step 9's item 6 in `docs/runbooks/failover/RB-wave.md`, the release that
step 7 of `docs/runbooks/failover/RB-retirement.md` names, and the releases
of step 3's Deviation. Two sentences of that Deviation's item on
`AlreadyBound` stated a start of their own, item 2's read and the read of
the record; they name the Rollback's interval now.

**The interval.** From the `bound` line of the bind that wrote the record
through the release's return. Where that bind ended by its own rollback and
printed no `bound` line, and the record is of this boot, the interval begins
at that bind's line that opens `kestrike-bind: mappings failed:`. Where such
a line is a release's, the record is the one of the binding that the release
was undoing, and the interval begins at that binding's `bound` line. The
command kept beside the line in step 3's Evidence tells a bind's line from a
release's, and so does the journal of the unit `kestrike-bind.service`,
which holds runs of the bind alone. Kept output that lacks its command tells
nothing, and the vouch is then not given.

Reason for the second start: a record of this boot that stands behind a
bind's own line `mappings failed` is that bind's own, so the line holds the
span as a `bound` line does. A bind prints that line only where the removal
of its record, or the write of the earlier boot's record in its place,
failed (`Binder::bound` in `crates/kestrike/src/bind/binder.rs`), and four
states stand behind it:

| Bind | What failed | The record that stands |
| --- | --- | --- |
| plain | the unlink of its record, behind the return of its devices | its own, of this boot |
| plain | the removal of its record, behind the unlink | none |
| `--earlier-boot` | the write of the earlier boot's record, ahead of its rename | its own, of this boot |
| `--earlier-boot` | its own `mappings` step and then that write, each ahead of its rename | the earlier boot's, which it did not write |

The record of the fourth state is of another boot, and the exception below
takes it by its first form. Over a record of this boot a plain bind refuses
with `AlreadyBound` and a bind with `--earlier-boot` with
`EarlierRecord(ThisBoot)`, each ahead of every write.

**The one exception.** Where the read of the record that the release rests
on shows that the release writes nothing from the record to a device, the
interval begins at that read. The exception holds for a read that printed
one of these, and for no other read:

- a last line `record: of another boot: no read of a device`;
- for each address of the record, a `function:` line that reads
  `another one than the bind moved`, or a `driver:` and an `override:` line
  that both hold `unread:` and end in `No such file or directory`.

Reason: the clear of an earlier boot's record restores no device, and the
release writes nothing at an address whose function left or was taken, so
such a release does the same whatever put the record there. At every other
address the release writes what the record saved. It returns a device on
`vfio-pci` to its saved driver, and over a device that already stands on its
kernel driver, in the function that the bind moved, it still writes the
saved override and, for an ENI, the saved network values. So a read that
shows a device on its kernel driver is outside the exception.

**What the vouch names.** Whoever can restore or maintain the state
directory vouches that, the release's own acts apart, four things stand
unchanged over the interval: the directory's identity, its lock file, its
mappings file and the assignment of the device at the recorded address, with
no restore and no maintenance of the directory or of its mappings file. An
entry that an owner or a soak run makes in the directory is excepted where
the vouch accounts for that owner or run. The words "no other write of
them" are gone: a first bound soak makes `soak-store` in the state directory
ahead of its attach, so on that ordinary route the vouch was false or
withheld.

**A line that nobody holds.** Where the line that the interval begins at is
not among the operator's evidence, the vouch is not given, and the rule for
a vouch that is not given holds as it stood: the record stays, no release
runs, and the operator escalates.

**Why the interval starts at the bind's line and no value is compared.** Two
roads were open: the vouch's interval starts at `bound`, or the release is
shown the record that the bind published, by a value that the bind prints
and the inspector or the release compares. The first is taken. The vouch
exists and is extended. The second adds a value to the bind's print and a
comparison to the release's code, for an interval that the one who can
restore the directory already answers for.

Reason: the vouch began at the read of the record that the release rests
on. Between the bind's `bound` and that read, a restore can put back a valid
record of an earlier bind of the same devices in the same boot, with another
saved driver override or another network configuration of the ENI. The
inspector's read prints the record's identity and the driver, the override
and the function's mark that each device shows at the read, and nothing of
what the record saved (`record_reads` in
`crates/kestrike/src/bind/record_reads.rs`). The release writes the record's
saved driver, override and network values back (`Binder::restore` and
`Binder::restore_net_at` in `crates/kestrike/src/bind/binder.rs`). So every
condition of step 4 could hold while the release applied an earlier bind's
settings. A second read of the record is no cure, since nothing holds the
interval behind it, and the first read is none for the span ahead of it.

Weighed and not taken:

- An exception for every read that shows no device of the record on
  `vfio-pci`. Over a device on its kernel driver the release still writes
  the record's saved values, so the span ahead of the read would stay
  unheld for them.
- The interval from `bound` alone. Behind a bind's own rollback the operator
  would hold a record of this boot with no `bound` line, could make no
  release and no bind, and would escalate, on a way that works and that the
  fault does not touch.

Limits:

- The vouch is a person's word. No program compares the record that a
  release finds with the one that the bind published, and the inspector's
  read shows no saved value of the record.
- The line `mappings failed` reads the same from a bind and from a release.
  Only the command kept beside it tells whose it is.
- A row of
  `crates/kestrike-tools/tests/readiness_words/tables/runbooks.json` holds
  the vouch's passage in step 3's Rollback, a second one the two sentences
  of the Deviation, and the row of `volume-requirement.json` holds step 4's
  Action whole. They hold the runbook's words and nothing of what an
  operator does with them.
- No run stands behind the vouch: the runbook's section "What has been run"
  records 0 runs of step 4, and no rehearsal has asked for a vouch over this
  interval.
