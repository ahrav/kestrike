`on_signal` of `scripts/rust-lane.sh` waits for the timer of a `deadline`
only where its `kill` found a process at the timer's ID. The lane still
exits with no timer left to list: a `kill` that finds a process, a zombie
among them, names a timer the shell has not reaped, and the `wait` takes
its exit; a `kill` that finds none names a timer the kernel has already
given the shell. This narrows one sentence of
`docs/decisions/2026-12-06-0056-a-lane-self-test-waits-for-the-event-it-judges-and-a-stop-is-put-off-while-a-deadline-starts.md`,
"the handler waits for the timer it ends", to the timers that are still
there to wait for. Two cases of `scripts/test-rust-lane.py` bring the stop
to the shell at the one point that tells the two handlers apart, by a
trace of the shell they started: one sends the two signals by process ID,
the other brings on the limit of the lane's step as the workflow writes it,
under `timeout --kill-after`. Where the kernel refuses the trace, the
cases are not run and say so. Reason: a stop of a lane hung in the handler
until the lane's command ended by itself. One TERM to the shell's process
group, as `timeout` and a `killpg` send it, reaches the shell and the
timer, and the timer can exit first. Bash leaves a `wait` for a trapped
signal by a jump out of its signal handler, and where the kernel had just
ended the shell's `wait4` with the timer's exit, the jump drops that
exit: the kernel has reaped the timer, and the shell's job table holds it
as running. The handler's `wait` for it was then a wait for any child, and
the one child left was the command, which the handler stops only behind
that line. Under `timeout --kill-after` the shell was killed there at the
grace's end and the command, a session of its own that no signal of
`timeout` reaches, ran on behind the step. A host under load makes the
order by itself, in a part of its stops; the trace makes it in every run,
so the cases fail on the handler that always waits and need no load and
no span of a clock.
