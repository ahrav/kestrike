`scripts/hardware-lane.py` takes a case's leader for dead where the kernel
reports that it dumps the leader's core: `CoreDumping: 1` in
`/proc/<pid>/status`, with the signal in field 52 of `/proc/<pid>/stat`.
Where a deadline, a lane signal or a role's kill point finds the leader so,
the lane stops the group, which the kernel drops for the leader it dumps,
waits the case's grace for the kernel and records the signal as the case's
exit, and a dump that outlasts the grace leaves the group held with its
marker. The lane does not start its cases under a core limit of one byte,
the soft limit at which the kernel starts no dump helper. Behind an
acknowledged containment the lane waits for the members of a killed group to
end before the group's marker goes. A member is a process with any task that
is neither a zombie nor dead, since the main thread of a killed process ends
ahead of its other tasks. The kill has `KILL_SECONDS`, the 20 s of
`stop_group`'s two waits for the leader, and the members' wait gets what the
leader's reap left of them. A member alive at its end leaves the group with
its marker and with no second stop proof, and the case's record names the
members and the SIGKILL. A case the lane stopped records the wait status of
its reaped leader as `reaped`. Reason: the core of a crashed case is the
operator's evidence of a fault in the device path, the lane does not own the
hard limit that a soft limit of one byte needs, and the limit would leave
the kernel's teardown of the address space, in which a dead leader is
unreaped as well; the read gives a death by a signal one record whatever the
host's dump helper takes. The wait for a killed group's members draws on the
two waits of the kill and adds no window of its own because the hardware
job's kill-after is pinned to the grace, the stop window, the controller
window and those two waits, and a supervisor that the job's `timeout` kills
inside a longer path leaves the group's custody unknown where the lane would
have written it; no stop proof follows the wait because a killed process
takes no SIGSTOP, so the proof could only run to its limit; the wait is not
the case's grace because a case that closes on SIGTERM has spent its grace
when the kill comes.
