A case of `scripts/test-rust-lane.py` that judges what a stop leaves waits
for the event and then reads the state. `cancel` sends the runner's SIGINT,
waits for the step to end at the stop handler's 143 and then for every
process of the step to leave, and `await_untracked` waits the same way for
the other cases. `HANG`, 120 seconds, bounds each wait, and no case passes
or fails by the seconds an event took within it. Each long command of a
cancel case records the stop signal it handles, and `cancel` requires that
record of every one. The case of a stopped suite's tail takes its watchdog's
timer and its copier from stand-ins that wait for the suite's line and for
the stop's exit record. `deadline` of `scripts/rust-lane.sh` sets `STARTING`
while it starts its command and its timer, `on_signal` puts a stop off while
it is set, `deadline` runs the stop once `CHILD` and `TIMER` name both, and
the handler waits for the timer it ends. `stop_group` sends its TERM to the
leader's own process ID where the leader leads no group yet. Reason: two
cases failed once each. The case of a stopped suite's tail failed by load
with a correct lane: it rested on five seconds for a line to reach a pipe.
The other, a cancel case that listed its stub Cargo behind the step's exit,
failed by the start window of `deadline` and by no load: starvation of eight
kinds did not bring the failure back, and a sleep planted between
`setsid "$@" &` and `CHILD=$!` brought it in 3 runs of 3. Bash runs a trap
between two commands, so a stop in that window found no command to stop and
left it running behind the lane's exit, and one line lower the timer for its
whole limit. The process that `setsid "$@" &` forks leads no group until the
`setsid` program has called setsid(), so a TERM to the group alone reached
no process there, and the command started behind it and ran until the KILL
that follows 30 seconds of grace. A process that was sent KILL shows in
`/proc` until the host has run it, so a case waits for it to leave where it
read `/proc` once; no run of the cancel case showed that read fail it. The
runner kills a step's shell 10 seconds behind its SIGINT, so a stop that
reaches a command by that KILL alone leaves the command running, while a
wait of 120 seconds sees the step end at 143 with no process left: the
record of the signal tells the two apart on any host. The runner's 7.5
seconds stay in the two cases that judge how long a stop itself takes, a
stop while a finished batch drains and a stop right behind a leader's reap.
A wait of 120 seconds would hide a survivor that ends by itself sooner, so
the case of a drained deadline gives its timer a limit above the wait, and
the case of a stop in the window reads the timer when the shell has exited.
