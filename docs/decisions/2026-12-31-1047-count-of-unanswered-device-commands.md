# 2026-12-31. A serving owner's report entry states the count of device commands that its device held with no answer for 30 s or longer, and the alarm row `command-unanswered` tickets a rise of that count

A serving owner's report entry states the count of device commands that
its device held with no answer for 30 s or longer, which the serving
duties keep by their own sighting at each status they build (`Unanswered`
in `crates/kestrike/src/host/duties_unanswered.rs`), and the alarm row
`command-unanswered` tickets a rise of that count. The entry of 2026-12-28
in [Decisions](../DECISIONS.md) that opens "The host report stands at
schema 12" closes on the cost that a device that never answers raises
neither error count. This count is the surface for such a device, as far as
a status turn can prove what it counts. No form changes with it: the four
bytes of `entries.unanswered` stand in report schema 16 and link version
17 since the two entries of 2026-12-30 on that page, and the second of them
says that no producer states `unanswered` yet. The owner's entry now states
this count from the observation its duties hand it (`Observed::unanswered`
in `crates/kestrike/src/failover/report/observed.rs`, read in
`Owner::report_entry_at` of `crates/kestrike/src/net/owner.rs`); that
sentence stands on for the second owner.

**The duties count, and the report's producer leaves the SPDK driver's
count of timed-out commands unread.** The unit's specification named the
driver's count (`SpdkDisk::timeouts`). No plan of an owner names
a timeout for I/O commands (`timeout_io_us` of `Plan::spdk` in
`crates/kestrike/src/host/plan.rs` reads none, and the plan
names one for admin commands alone), so the driver registers
no timeout at its attach and that count reads 0 in every owner
that a host's plan starts. Other starts of this tree name such a
timeout, and no host's plan starts them. One is the late rig of the
measurement cell's gated owner (`config` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/gated/late_completion/rig.rs`),
which reads the driver's count itself; the soak's attach is another
(`spdk_for` in `crates/kestrike/src/soak/bound.rs`). Naming one would have the driver time
every command of the request path. So each status the duties build takes
a sighting (the first, each periodic one, one at a change of phase, the
one that ends the tenure, and the one built again behind a status the held
cell refused): it notes, by its token, each command of the tenure's command
table that the driver accepted and that has no answer. The sighting of the
turn that first sees a command dates nothing, since that turn's sample
stands ahead of the poll that may have submitted the command and every
status of the turn shares it. Nor does it know the command sent: a driver
can hold an accepted command for its next pick, as the SPDK driver holds
a read of an NVMe device in a list of its own and each other command as
a queue entry that waits for its doorbell (`submit_held` and `ring` in
`crates/kestrike/src/storage/device/spdk/disk.rs`), and the owner's poll
releases a waiting read behind the turn's ring. A sighting of a later turn,
whose sample stands above the noted one and whose tick proved the device's
completion queue empty, knows the command sent: that turn's pick ran behind
the acceptance and handed the device each command accepted ahead of it. A
sighting of a turn later still dates the command by its own sample, which
stands behind that pick and so behind the send. A later sighting counts
such a command, once for its life in the table, where its own turn's
tick proved the device's completion queue empty and that turn's sample,
taken ahead of its poll, stands 30 s or more above the date. A counted
command therefore went 30 s or longer with no answer at its device: its
age starts no earlier than its send, it is judged no later than the pick
that is the proof, and a turn whose poll ran no tick, as one that ended
behind a recovery of the transport, knows no send and counts nothing
(`Owner::owed_commands` in `crates/kestrike/src/net/owner.rs`). The
sighting reads the table through a shared borrow and takes no reading of
the turn clock: it sends no device command, and no line of a request's or a
completion's path changes. The count reads a known 0 from the duties' first
status, unknown for duties with no link, and starts at 0 with each tenure.

**The row `command-unanswered` has the catalog's standing form of a
rise of 1 over one report with its saturated value, at ticket severity
on the device route, and no code acts on the count.** That form fires
on the first rise of a run of reports, and a rise on the next report
raises nothing more. A report at the largest value, 4,294,967,294,
fires each time, also next to a firing. A tenure's first known count
above zero is a rise from zero where the report one sequence below, of
the same writer boot, held no entry of that tenure. Like every rise it
fires where the report before it showed none: a run of rises belongs to
the series of the host, the shard and the volume, whatever the tenure,
so behind a report on which the tenure before rose, a successor's first
count below the largest value raises nothing more. A first count of zero
fires nothing, so a restart's fresh zero raises nothing, and an unknown
count is no rise. The host agent keeps a tenure's last status for a
rise of the count, as it does for each other count it keeps one for
(`Agent::kept_counts` in `crates/kestrike/src/host/agent.rs`), so a
count that first stands in the status that ends a tenure reaches the
next report. That matters if the tenure ends, and a device's silence
ends none: the serving loop ends a tenure on a lost device, a poisoned
owner, a closed transport, a failed metadata write or a withdrawal
(`ended` in `crates/kestrike/src/host/serve.rs`), and a tenure whose
device stalls can serve on once the device answers. This extends the entry of
2026-12-28 on that page on the kept last status: its three counts are
four with this one. The catalog's row names the procedure and no section
of it: `RB-hold-device` in the row's `runbook` member
(`crates/kestrike/src/failover/report/alarms.json`), which
`docs/runbooks/failover/index.json` gives the file
`docs/runbooks/failover/RB-hold-device.md`. The section of that file for
this row is "A device command that the device held with no answer",
whose three steps read and route. Reason: the count says that a device
held a command and not why, and a ticket costs no tenure. Step 5 of
`docs/runbooks/failover/RB-activation.md` names the row as its seventh
and keeps its gate closed until the evaluator a deployment runs fires
the row on a report that the deployment's own build sealed.

**The runbook's section lists three misses of the count, where an
operator reads them, and a fourth stands in the code's text and here;
the contract's unit text of `entries.unanswered` states the count's
meaning in short.** The count misses an admin command,
which the driver sends outside the table, and a command whose driver call
never returned. It never counts a command ahead of its thirtieth second,
and no bound holds on how far behind that second it counts one: the first
sighting comes with the first status built behind the submit, the send
is known on the first proven turn behind that one, and the date comes
with the next status of a later sample, which needs no proof. The duties'
knowledge that a command sent and the count each wait for a proven turn,
and the send itself waits for none, so a held command stays uncounted while
each status turn's pick delivers a completion or has no room. A command
short of its count at the tenure's end stays uncounted, and the tenure's
last status still counts one that qualifies on it. Those are the three
items of the list "The count misses" in the runbook's section: the admin
command, the command whose driver call never returned, and the held
command for as long as no status turn proves the queue empty, with the
tenure's end in that third item. The module's text of
`crates/kestrike/src/host/duties_unanswered.rs` states the three and a
fourth, which stands there, in the text of the field
`Observed::unanswered` and here: a command that is
answered behind its thirtieth second and ahead of a status turn that
qualifies to count it is never counted, so a count of zero does not show
that no command took longer than 30 s. A counted command may
still be answered, and the count does not fall. The 30 s is the bound a
bootstrap gives each of its metadata commands (`BOOTSTRAP_COMMAND_BOUND_US`
in `crates/kestrike/src/storage/volume/metadata.rs`), so the tree holds
one number for a command its device does not answer. That number is
adopted for a served command with no measurement of its own.

**What the count costs, none of it measured.** Each linked tenure holds
one sighting for each slot of its command table, in an array that the
first status turn allocates on the serving thread, outside the start's
budget (`Unanswered::turn`). Each status the duties build, one built
again behind a status the held cell refused among them, reads every slot
of the table on the owner's thread. The host agent holds a fourth 64-bit
count for each volume's row (`Received::sealed` in
`crates/kestrike/src/host/agent.rs`). A kept last status is a boxed
status that stands in the next sealed report in the place of its
volume's row, which by then holds the successor's status, and a later
kept status of the volume or the restart grace can take it out before a
report carried it. No device command and no act on the tenure follows
the count. What it changes is which entry a report carries, and a count
that stands at the largest value tickets on each report.

**Not taken, each with its cost.** The driver's count behind a timeout
named in the plan: the driver then times every command of the request
path, which needs its own measurement. A second field for the age of
the oldest unanswered command: it needs a further form of the report,
and no row or procedure reads an age. A date that needs no pick behind
the acceptance, by the first status of a later turn: a read that the
driver took and had not sent would be dated on a turn that ran no tick,
and a pause of the owner's thread behind that turn would count it against
a device that held it for the length of one pick. A reading of the turn
clock at the step that first sees a command, which would date it sooner:
a late date is the safe side for a count that must never come early,
and a status turn that reads the clock once more is another history for
a test double that drives itself from the readings of the turn clock,
as the measurement cell's gated owner does. An act on the count, such as
an end of the tenure: a counted command may still be answered, so the
act can cost a tenure that would have served; the stall procedure and
the page on a stale Report stand for a device that answers nothing.

This decision replaces no earlier one. For this count it ends the sentence
of the second entry of 2026-12-30 that no producer states `unanswered`,
and it extends the entry of 2026-12-28 on the kept last status, as
stated above.
