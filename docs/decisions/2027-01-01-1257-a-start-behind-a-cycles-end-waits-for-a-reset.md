# 2027-01-01. A start behind the end of a store cycle waits for a reset, by the supervisor's record

An owner that ends its store cycle leaves with status 9, and its next start follows a reset. The unit's
`RestartPreventExitStatus=2 9` held that for one activation alone: a boot, a `systemctl start` or the
exercise's `start` began a new supervisor, whose shell knew no earlier end and started a child over the
store the cycle had ended on. Six choices close it.

**The fact is the supervisor's record, and no mark of its own.** The record of the state directory
(`crates/kestrike/src/bind/supervise/record.rs`) holds each child's end, stands across activations and
boots, and is emptied by a reset. Its newest whole `end` line already says how the last cycle ended.
Reason: a second mark would give one fact two owners, and every reset would have to clear both.

**The supervisor refuses, at its start and ahead of its first child.** Behind its lock on the state
directory and ahead of its one read of the host key, the shell reads the record's newest end through the
record's own descriptor. Where that end is an exit that the caller's table reads as one behind which the
next start follows a reset (`Exited::reset`, set for status 9 alone), it starts no child and returns
`Stopped::Unreset`. The word `supervise` then prints one line that names the reset and the record and
ends. Reason: the supervisor is the unit's process, so the refusal stands where every activation passes,
and it is read under the lock that gives the record its one writer.

**One read admits a start, and it is held to more than the read for display.** The read takes no record
that another user owns or that its group or others can write, and none that has a second name; the record
is opened held to the state directory's mount. It walks the record back from its end in pieces of 16 MiB
to the newest whole `end` line, so the lines that stand behind a cycle's end, however many, do not hide
it. A record that fails the rule ends the start short, with one line that names the record, its owner,
its mode and its links. Reason: a start is not let go by bytes that another user could have written, and
a record whose last 16 MiB hold no end is not a record that a reset emptied. A refusal there would ask an
operator for a reset that no recorded end calls for, so the read resolves the end and does not refuse.
The word `status` reads the record for display, by the last 16 MiB and with no such rule, as before.

**A refused start writes nothing into the record.** The record's bytes are the same before and behind it.
Reason: the record stays the list of what children did, one fact with one writer's meaning, and a start
that starts no child adds nothing to it. A line of the refusal would also have to restate its end to keep
the fact inside the part of the record a reader examines, a need the line itself would make. The refused
start shows in the unit's journal and in its status.

**The refusal ends with status 9 again.** Reason: the cycle has ended and the next start follows a reset,
which is that status's meaning, so the unit's rule and every reader of exit statuses hold with no new
status. The unit does not restart on it.

**The word `run` refuses as well where no supervisor started it.** A `run` whose command line names no
status descriptor was started by no supervisor, so nothing read the record for it. Right behind its
configuration and ahead of its key file it takes the supervisor's lock of the state directory, without
waiting, reads the record under it by the same read, and keeps the lock until it has the owner lock.
Where the record's newest end is a child's exit with status 9 it starts nothing and ends with status 9
and one line that names the reset and the record. Where a supervisor holds the lock, the run ends at once
with status 1 and one line that says so, with nothing read. Where no record stands it starts as before: an
owner that no supervisor ever ran over a state directory is outside the rule, since nothing there recorded
an end. A record that stands and does not read, or that fails the read's rule, ends the run with status 1,
since nothing then shows that the cycle is open. A run that a supervisor started reads no record: its
supervisor read it, under its lock. Reason: the rule is of the store's cycle and not of who starts the
owner. A read with no lock would go stale: a supervised child could end its cycle, and its supervisor
record that end, between the run's read and its owner lock. Under the lock no supervisor appends an end
behind the read, and beside a live supervisor a run ended at the owner lock before, with the same status.

What stays as it was: a start behind an end of any other status, behind an end by a signal of any number,
behind a record with no end and behind an `end` line that a write left in part. A refusal's status 2 is a
last end of its supervision and holds no later start: its operator's correction changes a file, a key or a
host, and nothing of the state directory.

Limits. The rule holds an end that the record states. The record is written with no sync, so an end whose
line a loss of power took ahead of the kernel's write-back is not held, and neither is one whose line no
supervisor wrote, as where the supervisor was killed between its child's exit and the append. A reset
runs under the owner lock and takes no lock of a supervisor. So an end that a supervisor appends behind a
reset, which ran between its child's exit and the append, asks for a second reset: the rule errs to the
hold. And a reset empties the record ahead of its last step, the first record of the store session's
log, so a reset that fails at that step has ended the hold of the start though it did not complete.
The reset's order is its own rule, under which a session's first open stands behind every removal and
emptying, and this change leaves it.

This replaces one clause of the entry of 2026-12-29 in `docs/DECISIONS.md` that opens "A supervisor's
`start` line states, in one field, `executable-sha256=`": "the record is what an operator reads of a
supervisor and nothing of it is read back into a start". One fact of the record is read back into a
start from here on, its newest end. The rest of that entry stands: a start whose image is not read is
recorded and not refused.
