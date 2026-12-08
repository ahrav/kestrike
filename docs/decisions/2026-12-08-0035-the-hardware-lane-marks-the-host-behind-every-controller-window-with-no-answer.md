Behind every window in which a controller gave `Lane.ask` of
`scripts/hardware-lane.py` no answer, the lane kills the controller's
group, as before, and then writes the marker with no group,
`controller-<episode>-<pid>.json`, whatever it reads of the killed
controller, and the role exits 4. Where the controller ended and its pipes
closed inside `REAP_SECONDS`, the record's `answer` and the custody line
say so, that the lane read no process of the controller, and that one that
left its session and released the pipes may still be at work, and the
marker records no process. The marker's release condition names the
controller's command with its verb: `no process that <command> started is
left on the host`. This entry corrects the entry of 2026-12-07 19:50
(`docs/decisions/2026-12-07-1950-the-60-s-of-a-hardware-lane-s-close-rest-on-bounded-waits-and-the-wait-for-a-killed-controller-is-one.md`),
which wrote the marker only for what outlived the bound, a controller that
had not ended or the holder of its pipes, and said that a process that left
the controller's session and released the pipes gets no marker, behind a
window with no answer as behind an answer, so that a controller must leave
none behind. That now holds behind an answer alone: a controller that
answered was not killed at its work, its answer is its word on what it
left, and the lane writes no marker behind it. Behind the relay of a
containment channel a window with no answer and a clean kill left the role
at exit 1; it now exits 4, and a sweep starts no further role. No wait
moves and `CLOSE_SECONDS` stays 60 s. Reason: a process leaves a process
group and a session by `setsid()` and a pipe by closing it, so the two
readings the lane has of a killed controller, its pipes and its reap, do
not hold every process the controller started, and a helper outside both
worked on the devices beside the roles a sweep started next. What does
hold every such process is a cgroup, a PID namespace or ancestry under a
subreaper, and the lane has none of them as it stands: a plain user gets a
cgroup only from a user service manager, which a runner's job need not
have, a PID namespace only inside a user namespace, where a controller's
`sudo` does not work, and a subreaper only as a process of its own between
the lane and each controller, since the lane as subreaper would keep each
dead orphan of a case as a zombie that reads as a live group. So the lane
does not decide by a reading that cannot see the process: the window with
no answer itself marks the host. The cost is one marker for an operator to
remove behind a controller that was killed cleanly; behind a `contain` of
a close the case's group is held and the role exits 4 in that case
already. The release condition names the command because the owner of the
controller knows what it starts, which is the one account of those
processes the host keeps.
