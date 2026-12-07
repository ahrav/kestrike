A stop proof of `scripts/hardware-lane.py` judges the members of a case's
group that can still run: `group_running` leaves out a member whose
`/proc/<pid>/status` reads `CoreDumping: 1` once each of its tasks reads
stopped, ended, sleeping (`S`) or idle (`I`), and it reads the dump ahead
of the tasks. A dumping member with a task in any other state counts as
running. A member left out does not hold back the controller's question in
`contain_or_hold`, and an acknowledgement kills the group, which ends the
dump. A group that `hold` leaves with a member the kernel still dumps is
reported as `unknown` custody, and its custody line names the dump and says
that the member keeps its memory until the dump ends; the `stopped` line
names the member as well. This corrects the entry
`docs/decisions/2026-12-07-0330-the-hardware-lane-reads-a-leader-the-kernel-still-dumps-and-sets-no-core-limit.md`,
by which a dump that outlasts the grace left the group held. Reason: the
kernel drops a SIGSTOP for a process it dumps, so a proof that waited for
the member to read as stopped ran its whole 10 s and failed, twice where
`hold` repeated it, and the record said that a member ran on behind a
SIGSTOP where none could run. The flag alone does not leave a member out
because the kernel reports the dump from the moment the dumping thread
takes it and only then kills the member's other threads and waits for each
to park, so a thread inside a kernel operation, a device's among them, can
still work while the flag reads 1, and a proof that passed there would have
the controller reset or detach a device under that operation. On Linux 6.18
a live dump reads the dumping thread as `D` while it waits for the others
to park, as `R` while it writes the core and as `S` while it waits on the
core's reader, and each parked thread as `I`, so the proof passes at the
first poll that finds the writer waiting. A kernel that reads a parked
thread as `D` keeps a member of several threads in the proof for the whole
dump, and the proof then fails at its limit as it did, with the dump named
in the custody line: the lane tells a parked thread from a working one by
the state `/proc` documents and not by the kernel's task flags, whose
values are no interface. The custody word is not `held` because the member
gives its memory back when the dump ends, whatever the lane does. The
controller is asked beside a dumping member because that memory goes with
or without an answer, so the sooner the devices are contained the better,
and a path with no acknowledgement ends in the same hold with the dump
named.
