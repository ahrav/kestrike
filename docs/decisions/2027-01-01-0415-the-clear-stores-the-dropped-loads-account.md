# 2027-01-01. The clear of a refused checkpoint stores the refusal and the cause of the load that it drops

The entry of 2026-12-31 on the
[readers of a dropped load's account](2026-12-31-2235-readers-of-the-dropped-load-account.md)
gave shard format 8 its readers. This build is its one writer. Reason: the
pair stood in the memory of the process that cleared, and only where the
clear's reply arrived, so a lost reply and a lost host each left an empty
cache that named no reason.

(1) `dropped` and `Client::drop_checkpoint` take the refusal and the cause as
a required value and write them by the one exact-version write that clears the
checkpoint. So the account commits exactly when the clear commits. That rests
on STORE-CONTRACT, an external assumption. `fall_back_owner` reads both from
the owner ahead of the call. Where the load names no refusal or no cause, it
makes no store request, and the record keeps its checkpoint. Nothing infers a
drop from an unknown reply or from a record with no checkpoint. A clear needs
a capture of an earlier epoch of its generation, so it stores no account below
`E = 2`. The invariant kept: the clear is one write, conditioned on the version
of the read that it was decided on.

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
recovery status. In the entry there of 2026-12-25 on the grade of a renewed
tenure it replaces what the entry says of the drop's record: that it lives in
the status of the clearing process alone, that a cold incarnation in a process
of its own reports neither field, and that a carrier of the status is not
begun. In item (4) of the entry of 2026-12-31 it replaces the sentence on a
record with no account. A file in the state directory of the host that cleared
was the other place. It is not taken: it is lost with the host.

(4) The order of builds. No composition of this build that drops writes to a
store until every client of that store reads format 8 and keeps an account
that it read, lab owners and the reconciler among them. Three things have to
read it: each running process, each executable that a restart would take and
each artifact that a rollback would take. The evidence on the processes that
the wave's runbook asks for shows it. A fresh host report alone does not: an
agent of this build can still seal the last good status of an older standby.
No clear of an older build may be left unanswered either, since it could still
commit with no account. Behind the first account the lowest build that a
rollback may name is one that reads format 8 and keeps what it read. The
production gates stay closed.

(5) The grade's rule stays. A restart or a transfer whose renewed tenure
reports a dropped load grades `load-damage`, also where the drop is older than
the action, and the halt lasts for that tenure's whole attach. The runbooks say
how the operator reads the drop's age, and that an older drop alone is no
ground for a rollback.

Limits, named here and not settled:

- The write that names the next checkpoint ends the account, and so does a
  flip or a supersession. No report has to carry it first. Where the host is
  lost behind such a write and ahead of its first sealed report, no place
  holds the pair any more.
- A tenure that never captures keeps the account, and each restart that a
  rollout admits over the record grades it.
- A record that an older build cleared holds no account, so its cold opens
  name no reason. Over such a record a process of the build before this one
  still reads its own memory: where a second clear of its own committed with
  no reply, it can report the pair of the first.

The device suite's start with no checkpoint clears one that no load refused.
The account it hands the clear is made up for the call, and no evidence rests
on it. The cases run on the simulated disk, the store double and the
reservation double. No run on a device stands behind this entry.
