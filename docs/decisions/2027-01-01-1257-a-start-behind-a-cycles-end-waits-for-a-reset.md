# 2027-01-01. A start behind the end of a store cycle waits for a reset, by the supervisor's record

An owner that ends its store cycle leaves with status 9, and its next start follows a reset. The unit's
`RestartPreventExitStatus=2 9` held that for one activation alone: a boot, a `systemctl start` or the
exercise's `start` began a new supervisor, whose shell knew no earlier end and started a child over the
store the cycle had ended on. Five choices close it.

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

**A refused start writes nothing into the record.** The record's bytes are the same before and behind it.
Reason: the record stays the list of what children did, one fact with one writer's meaning, and a start
that starts no child adds nothing to it. A line of the refusal would also have to restate its end to keep
the fact inside the part of the record a reader examines, a need the line itself would make. The refused
start shows in the unit's journal and in its status.

**The refusal ends with status 9 again.** Reason: the cycle has ended and the next start follows a reset,
which is that status's meaning, so the unit's rule and every reader of exit statuses hold with no new
status. The unit does not restart on it.

**The word `run` refuses as well where no supervisor started it.** A `run` whose command line names no
status descriptor was started by no supervisor, so nothing read the record for it. It reads the record by
the reader's public road, right behind its configuration and ahead of its key file and of the owner lock,
and where the record's newest end is a child's exit with status 9 it starts nothing and ends with status 9
and one line that names the reset and the record. Where no record stands it starts as before: an owner
that no supervisor ever ran over a state directory is outside the rule, since nothing there recorded an
end. A record that stands and does not read ends the run with status 1, since nothing then shows that the
cycle is open. A run that a supervisor started reads no record: its supervisor read it, under its lock.
Reason: the rule is of the store's cycle and not of who starts the owner, and the reader is the one the
word `status` reads the same record by.

What stays as it was: a start behind an end of any other status, behind an end by a signal of any number,
behind a record with no end and behind an `end` line that a write left in part. A refusal's status 2 is a
last end of its supervision and holds no later start: its operator's correction changes a file, a key or a
host, and nothing of the state directory.

Limits. The rule holds an end that the record states. The record is written with no sync, so an end whose
line a loss of power took ahead of the kernel's write-back is not held, and neither is one whose line no
supervisor wrote, as where the supervisor was killed between its child's exit and the append. A `run` that
is started by hand between a supervised child's exit and its supervisor's `end` line reads a record that
does not hold that end yet.

This replaces no decision.
