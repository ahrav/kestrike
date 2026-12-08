Where the wait of `Lane.ask` of `scripts/hardware-lane.py` for a killed
controller passes `REAP_SECONDS` with a pipe still open, the lane reads the
holders of each open pipe from `/proc` by the pipe's inode ahead of closing
its ends, and names them: the record's `answer` and the custody line read
`held by process <pid> of process group <group>` for each holder, or
`held by a process the lane could not name` where the read finds none, and
the marker `controller-<episode>-<pid>.json` records `processes`, the start
time of each process the lane read, by process ID: the holders, and the
controller where it had not ended. The custody line ends `the host is left
for an operator`. `held_custody` releases nothing by the end of the recorded
processes. This entry corrects the entry of 2026-12-07 19:50
(`docs/decisions/2026-12-07-1950-the-60-s-of-a-hardware-lane-s-close-rest-on-bounded-waits-and-the-wait-for-a-killed-controller-is-one.md`)
in two sentences. It said that the `answer` states that the pipes were still
open; the `answer` now also states which processes held them. And it gave
`a process that left the controller's session` as the holder of the pipes
and as the reason the marker has no group; a member of the controller's
group that the SIGKILL has not ended yet holds the pipes the same way, and
the marker has no group because what a holder has started since is in no
group the lane knows. No wait moves. Reason: the lane's ends of the pipes
are the one handle that names their holders, and the close gave it up
unread, so the marker held the killed group's ID alone and its release
condition, that no process of that controller is left on the host, gave an
operator no process to start from. The recorded processes release nothing
because a holder may have started a process that holds no pipe, so their
end does not show that nothing of the controller is left.
