# 2027-01-01. The clear of a refused checkpoint stores the refusal and the cause of the load that it drops

The entry of 2026-12-31 on the [readers of a dropped load's
account](2026-12-31-2235-readers-of-the-dropped-load-account.md) gave shard
format 8 its readers. This build is the first that introduces it, by a clear;
the build of that entry writes an existing account back. Reason: the pair
stood in the memory of the process that cleared, and only where the clear's
reply arrived, so behind a clear that committed, a lost reply or a lost host
could leave a cold cache that named no reason.

(1) `dropped` and `Client::drop_checkpoint` take the refusal and the cause as
a required value. `dropped` builds the cleared record with both in it.
`Client::drop_checkpoint` can refuse ahead of any request. Where it sends, it
sends one exact-version write, alone or in a batch, and a retry that its
configuration allows behind a silent ask or a throttle sends that same write
again, so at most one commits. So the account commits exactly when the clear
commits. That rests on STORE-CONTRACT, an external assumption.
`fall_back_owner` reads both from the owner ahead of the call. Where the load
names no refusal or no cause, it makes no store request, and the record keeps
its checkpoint. Nothing infers a drop from an unknown reply or from a record
with no checkpoint. A clear needs a capture of an earlier epoch of its
generation, so it stores no account below `E = 2`. The invariant kept: the
clear is one write, conditioned on the version of the read that it was decided
on.

(2) The shard row declares reads and writes of 2 to 8. NO-NEW-ACCOUNT and
`SHARD_STORED_MAX` leave. They held a build that kept an account and
introduced none, and item (2) of the entry of 2026-12-31 states that build and
no longer this one. The deploy gate keeps its arm for a stored format 8, since
a build that reads 2 to 8 and writes 2 to 7 can stand beside this one.

(3) The shard record is the one source of the pair. The recovery status loses
its cold-fallback record with everything that carried it, and the entry of a
cold open names no refusal and no cause where its record holds none. This
replaces the second sentence of the entry of 2026-12-03 on the fallback's
verdict in [Decisions](../DECISIONS.md), that the pair stays in the volume's
recovery status. Of the entry there of 2026-12-21 it replaces the mark in the
memory of the dropping caller, which that entry put in that sentence's place on
two returns of the clear, and the missing carrier that it named as a gap. What
that entry says of a drop that sends no request, of a clear that no successor
follows and of the alarm row and the grade stays. In the
entry there of 2026-12-25 on the grade of a renewed tenure it replaces what
the entry says of the drop's record: that it lives in the status of the
clearing process alone, that a cold incarnation in a process of its own
reports neither field, and that a carrier of the status is not begun. In item
(4) of the entry of 2026-12-31 it replaces the sentence on a record with no
account and the comparison with the recovery status ahead of it: an attach
that opens cold reads the pair once, at its start. Of the entry of 2026-12-25
it also replaces the row `load-refused` that stays silent, the restart whose
clear no row reports, and the sixth condition as an open one. The entry of
2026-12-03 points to the entry of 2026-12-13 for the refusals at the store
call; beside them, a drop that the verdict allows sends no clear where the
owner lacks the refusal or the cause. A file in the state directory of the
host that cleared was the other place. It is not taken: it is lost with the
host.

(4) The order of builds. No composition of this build that drops writes to a
store until every client of that store reads format 8 and keeps an account
that it read, lab owners and the reconciler among them. Three things have to
read it: each running process, each executable that a restart would take and
each artifact that a rollback would take. The evidence that the wave's runbook
asks for shows it for the processes of the listed hosts and for the
reconciler. For each other client, each restart's executable and each rollback
artifact, that build's own format set shows it. A fresh host report alone does
not: an agent of this build can still seal the last good status of an older
standby. No clear of an older build may be left unanswered either, since it
could still commit with no account. Once a build that declares writes of shard
format 8 has run against a store, the lowest build that a rollback may name is
one that reads format 8 and keeps what it read. The production gates stay
closed.

(5) The grade's rule stays. A renewed tenure whose entry reports a dropped
load grades `load-damage` where the grade comes to that check, also behind a
restart whose drop is older than the action. A transfer carries no such
record, since its write asks for a named checkpoint. The entry holds the pair
for the tenure's whole attach, its end by failed journal writes included. The
wave's runbook dates a drop by the record read ahead of the action where that
record already holds its account, and it gives no rollback on the refusal that
a cold open reports, since no record that it reads names the build that
dropped.

Limits, named here and not settled:

- The write that names the next checkpoint ends the account, and so does a
  flip or a supersession. No report has to carry it first. Behind such a write
  no later start can read this drop from the record. Where a flip or a
  supersession comes before a cold open, or where the cold attach ends behind
  its next checkpoint, the drop stays unreported if no sealed report ever
  carried the pair.
- While no write names a checkpoint and the volume stays, the record keeps the
  account, and a restart over it whose cold tenure reports can be graded for
  the older drop each time.
- A record that an older build cleared holds no account, so on this build its
  cold opens name no reason. Over such a record a process of the build before
  this one still reads its own memory: where a second clear of its own
  committed with no reply, it can report the pair of the first.

The device suite's start with no checkpoint clears one that no load refused.
The account it hands the clear is made up for the call, and no evidence rests
on it. The cases run on the simulated disk, the store double and the
reservation double. No run on a device stands behind this entry.
